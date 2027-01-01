//! Strictly least-privilege `/companion/v1/*` HTTP/WS/SSE route table and handlers for the
//! opt-in Mobile AI Co-Pilot Companion Bridge.
//!
//! Intentionally excludes ALL desktop administration endpoints (`/mcp*`, `/api/vault/*`,
//! `/api/backup/*`, `/api/hosts*`, `/api/providers*`, `/api/config*`, raw desktop input,
//! file transfers, remote power, Playbook CRUD, Fleet dispatch, and Companion Bridge pairing
//! management itself).

use crate::agent::runner::{AGENT_RUNNER, StartAgentRunInput, list_all_pending_approvals};
use crate::agent::threads::{THREAD_STORE, is_valid_thread_id, thread_to_summary};
use crate::companion::proto::{
    CompanionApprovalDetail, CompanionHostSummary, CompanionPostCoopNoteRequest,
    CompanionResolveApprovalRequest, CompanionRunPlaybookRequest,
    CompanionSendThreadMessageRequest, CompanionSessionDetailResponse, CompanionSessionSummary,
    CompanionStopRunRequest, CompanionSummaryResponse, CompanionTakeOverResponse,
};
use crate::desktop::framebuffer::encode_rgba_as_jpeg_thumbnail;
use crate::desktop::guardrails::{build_ghost_action_preview_parts, default_host_guardrails};
use crate::desktop::session_manager::{DesktopSession, SESSION_MANAGER};
use crate::desktop::watchers::REGION_WATCHER_MANAGER;
use crate::playbooks::{RenderedPlaybook, render_playbook_for_execution};
use crate::server::companion::CompanionBridgeState;
use crate::server::companion::auth::{
    AuthenticatedCompanionSession, challenge_handler, companion_auth_middleware,
    companion_perimeter_middleware, logout_handler, verify_handler,
};
use crate::server::companion::events::{sse_events_handler, ws_events_handler};
use crate::store::config::{ConfigStore, is_valid_host_id};
use crate::types::{
    ActionSource, AgentRunState, AgentStepRecord, AgentStepStatus, ControlMode, CoopBoardKind,
    McpActivityStatus, PendingApprovalKind, SessionStreamEvent,
};
use axum::extract::rejection::JsonRejection;
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use serde::Deserialize;
use serde_json::json;
use std::collections::HashMap;
use zeroize::Zeroize as _;

pub fn build_companion_router(state: CompanionBridgeState) -> Router {
    let public_auth = Router::new()
        .route(
            "/companion/v1/auth/challenge",
            post(challenge_handler).layer(DefaultBodyLimit::max(512)),
        )
        .route(
            "/companion/v1/auth/verify",
            post(verify_handler).layer(DefaultBodyLimit::max(2048)),
        );

    let authed = Router::new()
        .route(
            "/companion/v1/auth/logout",
            post(logout_handler).layer(DefaultBodyLimit::max(256)),
        )
        .route("/companion/v1/summary", get(summary_handler))
        .route("/companion/v1/sessions/{id}", get(session_detail_handler))
        .route(
            "/companion/v1/sessions/{id}/snapshot",
            get(session_snapshot_handler),
        )
        .route(
            "/companion/v1/sessions/{id}/coop",
            get(session_coop_handler),
        )
        .route(
            "/companion/v1/sessions/{id}/coop/notes",
            post(post_session_coop_note_handler).layer(DefaultBodyLimit::max(4096)),
        )
        .route(
            "/companion/v1/sessions/{id}/take-over",
            post(take_over_session_handler).layer(DefaultBodyLimit::max(1024)),
        )
        .route(
            "/companion/v1/threads",
            get(list_threads_handler)
                .post(create_thread_handler)
                .layer(DefaultBodyLimit::max(16 * 1024)),
        )
        .route(
            "/companion/v1/threads/{id}",
            get(get_thread_handler)
                .patch(patch_thread_handler)
                .delete(delete_thread_handler)
                .layer(DefaultBodyLimit::max(4096)),
        )
        .route(
            "/companion/v1/threads/{id}/branch",
            post(branch_thread_handler).layer(DefaultBodyLimit::max(4096)),
        )
        .route(
            "/companion/v1/threads/{id}/send",
            post(send_thread_message_handler).layer(DefaultBodyLimit::max(64 * 1024)),
        )
        .route("/companion/v1/playbooks", get(list_playbooks_handler))
        .route(
            "/companion/v1/playbooks/{id}/run",
            post(run_playbook_handler).layer(DefaultBodyLimit::max(64 * 1024)),
        )
        .route("/companion/v1/runs", get(list_runs_handler))
        .route("/companion/v1/runs/{runId}", get(get_run_handler))
        .route(
            "/companion/v1/runs/stop",
            post(stop_runs_handler).layer(DefaultBodyLimit::max(4096)),
        )
        .route("/companion/v1/approvals", get(list_approvals_handler))
        .route(
            "/companion/v1/approvals/resolve",
            post(resolve_approval_handler).layer(DefaultBodyLimit::max(4096)),
        )
        .route("/companion/v1/events/ws", get(ws_events_handler))
        .route("/companion/v1/events", get(sse_events_handler))
        .route_layer(axum::middleware::from_fn_with_state(
            state.clone(),
            companion_auth_middleware,
        ));

    Router::new()
        .merge(public_auth)
        .merge(authed)
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            companion_perimeter_middleware,
        ))
        .with_state(state)
}

pub fn build_session_summary(sess: &DesktopSession) -> CompanionSessionSummary {
    let info = sess.get_info();
    let active_runs = AGENT_RUNNER.list_active_runs_for_session(&sess.id);
    let pending_mcp = sess.pending_mcp_approval_items().len();
    let pending_agent = active_runs
        .iter()
        .filter(|r| r.pending_approval_step_id.is_some())
        .count();
    let lease = sess.coop().snapshot();
    let watcher_count = REGION_WATCHER_MANAGER.list_session_watchers(&sess.id).len();
    CompanionSessionSummary {
        session_id: info.id,
        host_id: info.host_id,
        host_name: info.host_name,
        protocol: info.protocol,
        connected: info.connected,
        width: info.width,
        height: info.height,
        control_mode: info.control_mode,
        mcp_approval_mode: info.mcp_approval_mode,
        active_transport: info.active_transport,
        telemetry: info.telemetry,
        active_agent_run_count: active_runs.len(),
        pending_approval_count: pending_agent + pending_mcp,
        active_lease_holder: lease.active,
        watcher_count,
    }
}

pub fn strip_step_screenshot(mut step: AgentStepRecord) -> AgentStepRecord {
    step.screenshot_data_url = None;
    step
}

pub fn strip_run_screenshots(mut run: AgentRunState) -> AgentRunState {
    for step in &mut run.steps {
        step.screenshot_data_url = None;
    }
    run
}

/// Builds enriched `CompanionApprovalDetail` items across all open sessions using the exact
/// shared `build_ghost_action_preview_parts` helper also used by desktop `viewport.rs`.
pub fn build_companion_approval_details(store: &ConfigStore) -> Vec<CompanionApprovalDetail> {
    let base_items = list_all_pending_approvals();
    let active_runs = AGENT_RUNNER.list_active_runs();
    let mut out = Vec::with_capacity(base_items.len());

    for item in base_items {
        let sess_opt = SESSION_MANAGER.get_session(&item.session_id);
        let (desktop_width, desktop_height) = sess_opt
            .as_ref()
            .map(|s| s.dimensions())
            .unwrap_or((1280, 720));
        let guardrails = store
            .get_host(&item.host_id)
            .and_then(|h| h.guardrails)
            .unwrap_or_else(default_host_guardrails);

        let (raw_action, existing_meta) = match item.kind {
            PendingApprovalKind::AgentStep => {
                let step = active_runs
                    .iter()
                    .find(|r| {
                        item.run_id.as_deref() == Some(r.run_id.as_str())
                            || r.pending_approval_step_id.as_deref() == Some(item.item_id.as_str())
                    })
                    .and_then(|r| {
                        r.steps
                            .iter()
                            .find(|s| s.id == item.item_id)
                            .or_else(|| {
                                r.steps
                                    .iter()
                                    .rev()
                                    .find(|s| s.status == AgentStepStatus::AwaitingApproval)
                            })
                    });
                (step.and_then(|s| s.action.clone()), None)
            }
            PendingApprovalKind::McpCall => {
                let rec = sess_opt.as_ref().and_then(|s| {
                    s.mcp_activities().into_iter().find(|a| {
                        a.id == item.item_id && a.status == McpActivityStatus::AwaitingApproval
                    })
                });
                match rec {
                    Some(r) => (r.action, r.action_meta),
                    None => (None, None),
                }
            }
        };

        let (action, meta, guardrail_violation) = build_ghost_action_preview_parts(
            raw_action.as_ref(),
            existing_meta.as_ref(),
            &guardrails,
            desktop_width,
            desktop_height,
            || {
                "Blocked by host guardrail: hotkey contains an unrecognized key token.".to_string()
            },
        );
        let action_meta = if action.is_some()
            || meta.will_submit
            || meta.has_newline
            || meta.hotkey_has_unrecognized_key
            || meta.truncated_text_chars.is_some()
            || meta.truncated_hotkey_count.is_some()
        {
            Some(meta)
        } else {
            None
        };

        let snapshot_path = format!(
            "/companion/v1/sessions/{}/snapshot?maxWidth=960&format=jpeg",
            item.session_id
        );

        out.push(CompanionApprovalDetail {
            kind: item.kind,
            session_id: item.session_id,
            host_id: item.host_id,
            host_name: item.host_name,
            item_id: item.item_id,
            run_id: item.run_id,
            agent_label: item.agent_label,
            agent_color: item.agent_color,
            label: item.label,
            action_summary: item.action_summary,
            timestamp: item.timestamp,
            desktop_width,
            desktop_height,
            action,
            action_meta,
            guardrail_violation,
            snapshot_path,
        });
    }
    out
}

async fn summary_handler(State(state): State<CompanionBridgeState>) -> impl IntoResponse {
    let store = state.config_store();
    let live_sessions: Vec<_> = SESSION_MANAGER
        .list_sessions()
        .into_iter()
        .filter_map(|info| SESSION_MANAGER.get_session(&info.id))
        .collect();
    let mut sessions_by_host: HashMap<String, Vec<String>> = HashMap::new();
    let mut session_summaries = Vec::with_capacity(live_sessions.len());
    for sess in &live_sessions {
        sessions_by_host
            .entry(sess.host.id.clone())
            .or_default()
            .push(sess.id.clone());
        session_summaries.push(build_session_summary(sess));
    }

    let hosts: Vec<CompanionHostSummary> = store
        .list_hosts()
        .into_iter()
        .map(|h| {
            let active_session_ids = sessions_by_host.remove(&h.id).unwrap_or_default();
            let connected = !active_session_ids.is_empty();
            CompanionHostSummary {
                id: h.id,
                name: h.name,
                protocol: h.protocol,
                tags: h.tags.unwrap_or_default(),
                active_session_ids,
                connected,
            }
        })
        .collect();

    let active_runs: Vec<_> = AGENT_RUNNER
        .list_active_runs()
        .into_iter()
        .map(strip_run_screenshots)
        .collect();
    let pending_approvals = build_companion_approval_details(store);

    Json(CompanionSummaryResponse {
        desktop_version: crate::core_version().to_string(),
        desktop_name: super::desktop_display_name(),
        vault_locked: false,
        hosts,
        sessions: session_summaries,
        active_runs,
        pending_approvals,
        watchers: REGION_WATCHER_MANAGER.list_all_watchers(),
        recent_alerts: REGION_WATCHER_MANAGER.list_recent_alerts(),
    })
}

async fn session_detail_handler(Path(id): Path<String>) -> Response {
    let Some(sess) = SESSION_MANAGER.get_session(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Session not found: {id}") })),
        )
            .into_response();
    };
    let active_runs = AGENT_RUNNER
        .list_active_runs_for_session(&id)
        .into_iter()
        .map(strip_run_screenshots)
        .collect();
    let mut recent_mcp_activities = sess.mcp_activities();
    if recent_mcp_activities.len() > 50 {
        let drop_n = recent_mcp_activities.len() - 50;
        recent_mcp_activities.drain(0..drop_n);
    }
    (
        StatusCode::OK,
        Json(CompanionSessionDetailResponse {
            session: build_session_summary(&sess),
            active_runs,
            coop: sess.coop().full_snapshot(),
            recent_mcp_activities,
        }),
    )
        .into_response()
}

#[derive(Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct SnapshotQuery {
    max_width: Option<u32>,
    format: Option<String>,
    quality: Option<u8>,
    with_grid: Option<bool>,
}

async fn session_snapshot_handler(
    State(state): State<CompanionBridgeState>,
    Extension(auth_sess): Extension<AuthenticatedCompanionSession>,
    Path(id): Path<String>,
    Query(q): Query<SnapshotQuery>,
) -> Response {
    if !state.check_snapshot_rate_limit(&auth_sess.device_id) {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            Json(json!({ "error": "Snapshot rate limit exceeded (max 4 requests/second)." })),
        )
            .into_response();
    }
    let Some(sess) = SESSION_MANAGER.get_session(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Session not found: {id}") })),
        )
            .into_response();
    };

    let max_width = q.max_width.unwrap_or(960).clamp(320, 1600);
    let quality = q.quality.unwrap_or(78).clamp(35, 92);
    let with_grid = q.with_grid.unwrap_or(false);
    let wants_png = q
        .format
        .as_deref()
        .is_some_and(|f| f.eq_ignore_ascii_case("png"));

    let (bytes, content_type, dw, dh, frame_seq, input_epoch) = if wants_png || with_grid {
        match sess
            .capture_screenshot_with_frame(with_grid, Some(max_width), None, None, None)
            .await
        {
            Ok((shot, frame, epoch)) => {
                if wants_png {
                    (
                        shot.buffer,
                        "image/png",
                        shot.width,
                        shot.height,
                        frame.seq,
                        epoch,
                    )
                } else {
                    // Grid requested with JPEG output: transcode PNG bytes to JPEG off-thread.
                    let png_bytes = shot.buffer;
                    let jpeg_res = tokio::task::spawn_blocking(move || -> Result<Vec<u8>, String> {
                        let dyn_img = image::load_from_memory_with_format(
                            &png_bytes,
                            image::ImageFormat::Png,
                        )
                        .map_err(|e| format!("Grid snapshot decode failed: {e}"))?;
                        let rgba = dyn_img.to_rgba8();
                        crate::desktop::framebuffer::encode_rgba_as_jpeg(
                            rgba.width(),
                            rgba.height(),
                            rgba.as_raw(),
                            quality,
                        )
                    })
                    .await
                    .map_err(|e| format!("Snapshot worker failed: {e}"))
                    .and_then(|r| r);
                    match jpeg_res {
                        Ok(jpeg) => (
                            jpeg,
                            "image/jpeg",
                            shot.width,
                            shot.height,
                            frame.seq,
                            epoch,
                        ),
                        Err(err) => {
                            return (StatusCode::BAD_REQUEST, Json(json!({ "error": err })))
                                .into_response();
                        }
                    }
                }
            }
            Err(err) => {
                return (StatusCode::BAD_REQUEST, Json(json!({ "error": err }))).into_response();
            }
        }
    } else {
        let input_epoch = sess.coop().input_epoch();
        let (dw, dh) = sess.dimensions();
        let frame = match sess.capture_raw_rgba().await {
            Ok(f) => f,
            Err(err) => {
                return (StatusCode::BAD_REQUEST, Json(json!({ "error": err }))).into_response();
            }
        };
        let frame_seq = frame.seq;
        let jpeg_res =
            tokio::task::spawn_blocking(move || encode_rgba_as_jpeg_thumbnail(&frame, max_width, quality))
                .await
                .map_err(|e| format!("Snapshot worker failed: {e}"))
                .and_then(|r| r);
        match jpeg_res {
            Ok(jpeg) => (jpeg, "image/jpeg", dw, dh, frame_seq, input_epoch),
            Err(err) => {
                return (StatusCode::BAD_REQUEST, Json(json!({ "error": err }))).into_response();
            }
        }
    };

    let mut resp = (StatusCode::OK, bytes).into_response();
    let hdrs = resp.headers_mut();
    hdrs.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    if let Ok(v) = HeaderValue::from_str(&dw.to_string()) {
        hdrs.insert(header::HeaderName::from_static("x-desktop-width"), v);
    }
    if let Ok(v) = HeaderValue::from_str(&dh.to_string()) {
        hdrs.insert(header::HeaderName::from_static("x-desktop-height"), v);
    }
    if let Ok(v) = HeaderValue::from_str(&frame_seq.to_string()) {
        hdrs.insert(header::HeaderName::from_static("x-frame-seq"), v);
    }
    if let Ok(v) = HeaderValue::from_str(&input_epoch.to_string()) {
        hdrs.insert(header::HeaderName::from_static("x-input-epoch"), v);
    }
    resp
}

async fn session_coop_handler(Path(id): Path<String>) -> Response {
    let Some(sess) = SESSION_MANAGER.get_session(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Session not found: {id}") })),
        )
            .into_response();
    };
    (StatusCode::OK, Json(sess.coop().full_snapshot())).into_response()
}

async fn post_session_coop_note_handler(
    Extension(auth_sess): Extension<AuthenticatedCompanionSession>,
    Path(id): Path<String>,
    body: Result<Json<CompanionPostCoopNoteRequest>, JsonRejection>,
) -> Response {
    let Some(sess) = SESSION_MANAGER.get_session(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Session not found: {id}") })),
        )
            .into_response();
    };
    let req = match body {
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
    let default_author = format!("Operator ({})", auth_sess.device_label);
    let author = req
        .author
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(default_author.as_str());

    match sess.coop().post_board_note(
        None,
        author,
        "#38bdf8",
        CoopBoardKind::Operator,
        None,
        &req.text,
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

async fn take_over_session_handler(Path(id): Path<String>) -> Response {
    let Some(sess) = SESSION_MANAGER.get_session(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Session not found: {id}") })),
        )
            .into_response();
    };

    // Mirrors desktop `VersyxDeskWorkbench::take_over_session`:
    // 1. Stop all live agent runs targeting this session.
    // 2. Immediately preempt any active cooperative input lease and bump `input_epoch`.
    // 3. Switch Autonomous/Copilot mode back to Human (preserving Watch mode if active).
    let stopped_runs: Vec<_> = AGENT_RUNNER
        .stop_run_for_session(&id)
        .into_iter()
        .map(strip_run_screenshots)
        .collect();
    sess.coop().record_human_input();
    let current_mode = sess.get_info().control_mode;
    let final_mode = if matches!(current_mode, ControlMode::Autonomous | ControlMode::Copilot) {
        sess.set_control_mode(ControlMode::Human);
        ControlMode::Human
    } else {
        current_mode
    };
    let lease_snap = sess.coop().snapshot();
    let input_epoch = lease_snap.input_epoch;
    sess.broadcast_event(SessionStreamEvent::AgentLeaseUpdate {
        session_id: sess.id.clone(),
        lease: lease_snap,
    });

    (
        StatusCode::OK,
        Json(CompanionTakeOverResponse {
            ok: true,
            stopped_runs,
            control_mode: final_mode,
            input_epoch,
        }),
    )
        .into_response()
}

#[derive(Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct ListThreadsQuery {
    host_id: Option<String>,
    #[serde(default)]
    include_archived: bool,
}

async fn list_threads_handler(Query(q): Query<ListThreadsQuery>) -> Response {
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
        )
            .into_response();
    }
    let include_archived = q.include_archived;
    let list = tokio::task::spawn_blocking(move || match host_filter {
        Some(hid) => THREAD_STORE.list_threads_for_host_filtered(&hid, include_archived),
        None => THREAD_STORE.list_all_threads_filtered(include_archived),
    })
    .await
    .unwrap_or_default();
    let summaries: Vec<_> = list.iter().map(thread_to_summary).collect();
    (StatusCode::OK, Json(json!({ "threads": summaries }))).into_response()
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CreateThreadBody {
    host_id: String,
    title: Option<String>,
}

async fn create_thread_handler(
    body: Result<Json<CreateThreadBody>, JsonRejection>,
) -> Response {
    let Json(req) = match body {
        Ok(b) => b,
        Err(JsonRejection::BytesRejection(rej)) => return rej.into_response(),
        Err(err) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": format!("Invalid thread payload: {err}") })),
            )
                .into_response();
        }
    };
    let res = tokio::task::spawn_blocking(move || {
        THREAD_STORE.create_thread(&req.host_id, req.title.as_deref())
    })
    .await
    .unwrap_or_else(|e| Err(format!("Failed creating thread: {e}")));
    match res {
        Ok(thread) => (StatusCode::CREATED, Json(json!({ "thread": thread }))).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
    }
}

async fn get_thread_handler(Path(id): Path<String>) -> Response {
    if !is_valid_thread_id(&id) {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "Invalid thread ID." })),
        )
            .into_response();
    }
    let found = tokio::task::spawn_blocking(move || THREAD_STORE.get_thread(&id))
        .await
        .ok()
        .flatten();
    match found {
        Some(thread) => (StatusCode::OK, Json(json!({ "thread": thread }))).into_response(),
        None => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "Thread not found." })),
        )
            .into_response(),
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PatchThreadBody {
    title: Option<String>,
    archived: Option<bool>,
}

async fn patch_thread_handler(
    Path(id): Path<String>,
    body: Result<Json<PatchThreadBody>, JsonRejection>,
) -> Response {
    if !is_valid_thread_id(&id) {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "Invalid thread ID." })),
        )
            .into_response();
    }
    let Json(req) = match body {
        Ok(b) => b,
        Err(JsonRejection::BytesRejection(rej)) => return rej.into_response(),
        Err(err) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": format!("Invalid patch payload: {err}") })),
            )
                .into_response();
        }
    };
    if req.title.is_none() && req.archived.is_none() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "Provide at least one field to update (title or archived)." })),
        )
            .into_response();
    }
    let res = tokio::task::spawn_blocking(move || {
        THREAD_STORE.update_thread(&id, req.title.as_deref(), req.archived)
    })
    .await
    .unwrap_or_else(|e| Err(format!("Failed updating thread: {e}")));
    match res {
        Ok(thread) => (StatusCode::OK, Json(json!({ "thread": thread }))).into_response(),
        Err(e) if e.starts_with("Thread not found:") => {
            (StatusCode::NOT_FOUND, Json(json!({ "error": e }))).into_response()
        }
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
    }
}

async fn delete_thread_handler(Path(id): Path<String>) -> Response {
    if !is_valid_thread_id(&id) {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "Invalid thread ID." })),
        )
            .into_response();
    }
    let deleted = tokio::task::spawn_blocking(move || THREAD_STORE.delete_thread(&id))
        .await
        .unwrap_or(false);
    if deleted {
        (StatusCode::OK, Json(json!({ "ok": true }))).into_response()
    } else {
        (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "Thread not found." })),
        )
            .into_response()
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BranchThreadBody {
    message_id: String,
    title: Option<String>,
}

async fn branch_thread_handler(
    Path(id): Path<String>,
    body: Result<Json<BranchThreadBody>, JsonRejection>,
) -> Response {
    let Json(req) = match body {
        Ok(b) => b,
        Err(JsonRejection::BytesRejection(rej)) => return rej.into_response(),
        Err(err) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": format!("Invalid branch payload: {err}") })),
            )
                .into_response();
        }
    };
    if !is_valid_thread_id(&id) || !is_valid_thread_id(&req.message_id) {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "Invalid thread or message ID." })),
        )
            .into_response();
    }
    let res = tokio::task::spawn_blocking(move || {
        THREAD_STORE.branch_thread(&id, &req.message_id, req.title.as_deref())
    })
    .await
    .unwrap_or_else(|e| Err(format!("Failed branching thread: {e}")));
    match res {
        Ok(thread) => (StatusCode::CREATED, Json(json!({ "thread": thread }))).into_response(),
        Err(e) if e.contains("not found") => {
            (StatusCode::NOT_FOUND, Json(json!({ "error": e }))).into_response()
        }
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
    }
}

async fn send_thread_message_handler(
    Path(thread_id): Path<String>,
    body: Result<Json<CompanionSendThreadMessageRequest>, JsonRejection>,
) -> Response {
    if !is_valid_thread_id(&thread_id) {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "Invalid thread ID." })),
        )
            .into_response();
    }
    let Json(req) = match body {
        Ok(b) => b,
        Err(JsonRejection::BytesRejection(rej)) => return rej.into_response(),
        Err(err) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": format!("Invalid message payload: {err}") })),
            )
                .into_response();
        }
    };
    if req.goal.trim().is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "Prompt goal cannot be empty." })),
        )
            .into_response();
    }

    let tid_lookup = thread_id.clone();
    let Some(thread) = tokio::task::spawn_blocking(move || THREAD_STORE.get_thread(&tid_lookup))
        .await
        .ok()
        .flatten()
    else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "Thread not found." })),
        )
            .into_response();
    };

    let session = if let Some(sid) = req
        .session_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let Some(sess) = SESSION_MANAGER.get_session(sid) else {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({ "error": format!("Session not found: {sid}") })),
            )
                .into_response();
        };
        if sess.host.id != thread.host_id {
            return (
                StatusCode::CONFLICT,
                Json(json!({
                    "error": format!(
                        "Session \"{}\" belongs to host \"{}\", but thread \"{}\" is scoped to host \"{}\".",
                        sess.id, sess.host.id, thread.id, thread.host_id
                    )
                })),
            )
                .into_response();
        }
        sess
    } else {
        // Find an active session bound to `thread.host_id`.
        let found = SESSION_MANAGER
            .get_active_session()
            .filter(|s| s.host.id == thread.host_id)
            .or_else(|| {
                SESSION_MANAGER
                    .list_sessions()
                    .into_iter()
                    .find(|info| info.host_id == thread.host_id)
                    .and_then(|info| SESSION_MANAGER.get_session(&info.id))
            });
        match found {
            Some(s) => s,
            None => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({
                        "error": format!(
                            "No live session is currently open for host \"{}\". Connect on desktop first.",
                            thread.host_id
                        )
                    })),
                )
                    .into_response();
            }
        }
    };

    // Always use desktop's configured `active_provider` (provider: None) so mobile cannot override
    // provider credentials, base URLs, or CLI harness execution.
    match AGENT_RUNNER.start_run(StartAgentRunInput {
        session_id: session.id.clone(),
        goal: req.goal,
        display_goal: None,
        provider: None,
        autonomy_mode: req.autonomy_mode,
        max_steps: req.max_steps,
        grid_overlay: req.grid_overlay,
        parent_run_id: None,
        agent_label: req.agent_label,
        agent_color: req.agent_color,
        workspace_region: req.workspace_region,
        workspace_region_name: req.workspace_region_name,
        target_window: None,
        thread_id: Some(thread.id),
        reply_to_message_id: req.reply_to_message_id,
        target_agent_label: req.target_agent_label,
        skip_thread: false,
    }) {
        Ok(run) => (
            StatusCode::ACCEPTED,
            Json(json!({ "run": strip_run_screenshots(run) })),
        )
            .into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
    }
}

#[derive(Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct ListPlaybooksQuery {
    host_id: Option<String>,
}

async fn list_playbooks_handler(
    State(state): State<CompanionBridgeState>,
    Query(q): Query<ListPlaybooksQuery>,
) -> impl IntoResponse {
    let host_filter = q
        .host_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    Json(json!({ "playbooks": state.config_store().list_playbooks(host_filter) }))
}

async fn run_playbook_handler(
    State(state): State<CompanionBridgeState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    raw_body: Result<Json<CompanionRunPlaybookRequest>, JsonRejection>,
) -> Response {
    let mut body: CompanionRunPlaybookRequest =
        match crate::server::parse_optional_json_body(&headers, raw_body, "Invalid JSON body") {
            Ok(parsed) => parsed,
            Err(resp) => return resp,
        };

    /// RAII guard that deterministically zeroizes every parameter value in place on every exit path
    /// (normal return, early error return, or panic) without cloning secrets into unzeroized maps.
    struct ZeroizingParamsMap(HashMap<String, String>);
    impl Drop for ZeroizingParamsMap {
        fn drop(&mut self) {
            for val in self.0.values_mut() {
                val.zeroize();
            }
        }
    }

    let params_guard = ZeroizingParamsMap(std::mem::take(&mut body.params));

    let Some(playbook) = state.config_store().get_playbook(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Playbook not found: {id}") })),
        )
            .into_response();
    };

    let explicit_sid = body
        .session_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let session = match explicit_sid {
        Some(sid) => match SESSION_MANAGER.get_session(sid) {
            Some(s) => s,
            None => {
                return (
                    StatusCode::NOT_FOUND,
                    Json(json!({ "error": format!("Session not found: {sid}") })),
                )
                    .into_response();
            }
        },
        None => match SESSION_MANAGER.get_active_session() {
            Some(s) => s,
            None => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "error": "No active VersyxDesk session found." })),
                )
                    .into_response();
            }
        },
    };

    if let Some(ref scoped_host_id) = playbook.host_id
        && scoped_host_id != &session.host.id
        && !body.allow_cross_host
    {
        return (
            StatusCode::CONFLICT,
            Json(json!({
                "error": format!(
                    "Playbook \"{}\" is scoped to host \"{}\", but session \"{}\" targets \"{}\". Pass \"allowCrossHost\": true to run anyway.",
                    playbook.name, scoped_host_id, session.id, session.host.id
                )
            })),
        )
            .into_response();
    }

    let has_secret_param = playbook.params.iter().any(|p| p.secret);
    let rendered = match render_playbook_for_execution(&playbook, &params_guard.0) {
        Ok(r) => r,
        Err(e) => return (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
    };
    drop(params_guard);

    match rendered {
        RenderedPlaybook::Prompt {
            prompt,
            autonomy_mode,
            max_steps,
            display_summary,
        } => {
            // Security invariant: secret-parameter playbooks mask `display_goal`, set
            // `skip_thread: true` (never persisting secrets to `agent-threads.json`), and
            // disable `spawn_agents` automatically inside `AGENT_RUNNER`.
            // Non-secret Prompt playbooks omit `display_goal` (so `AGENT_RUNNER` does not treat
            // them as secret runs) and either attach to a valid caller-supplied thread on the same
            // host or create a dedicated thread titled after the playbook so mobile users can
            // watch live progress and read the final report.
            let mut created_dedicated_thread_id: Option<String> = None;
            let thread_id = if has_secret_param {
                None
            } else {
                let explicit_valid = body
                    .thread_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && is_valid_thread_id(s))
                    .and_then(|tid| {
                        THREAD_STORE
                            .get_thread(tid)
                            .filter(|t| t.host_id == session.host.id && !t.archived)
                            .map(|t| t.id)
                    });
                match explicit_valid {
                    Some(tid) => Some(tid),
                    None => {
                        let created = THREAD_STORE
                            .create_thread_in_memory(&session.host.id, Some(&playbook.name))
                            .ok()
                            .map(|t| t.id);
                        created_dedicated_thread_id = created.clone();
                        created
                    }
                }
            };
            let input = StartAgentRunInput {
                session_id: session.id.clone(),
                goal: prompt,
                display_goal: has_secret_param.then_some(display_summary),
                provider: None,
                autonomy_mode: body.autonomy_mode.or(autonomy_mode),
                max_steps: body.max_steps.or(max_steps),
                grid_overlay: None,
                thread_id,
                skip_thread: has_secret_param,
                ..Default::default()
            };
            match AGENT_RUNNER.start_run(input) {
                Ok(run) => {
                    let resolved_thread_id = run.thread_id.clone();
                    (
                        StatusCode::ACCEPTED,
                        Json(json!({
                            "ok": true,
                            "kind": "prompt",
                            "threadId": resolved_thread_id,
                            "run": strip_run_screenshots(run),
                        })),
                    )
                        .into_response()
                }
                Err(e) => {
                    if let Some(orphan_tid) = created_dedicated_thread_id {
                        let _ = THREAD_STORE.delete_thread_in_memory(&orphan_tid);
                        THREAD_STORE.schedule_persist();
                    }
                    (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response()
                }
            }
        }
        RenderedPlaybook::ActionSequence {
            steps,
            pause_before_submit,
            settle_ms,
            redact_text_telemetry,
        } => {
            match session
                .execute_playbook_action_sequence(
                    steps,
                    ActionSource::Api,
                    pause_before_submit,
                    settle_ms,
                    false,
                    redact_text_telemetry || has_secret_param,
                )
                .await
            {
                Ok(res) => (
                    StatusCode::OK,
                    Json(json!({
                        "ok": res.ok,
                        "kind": "action_sequence",
                        "status": res.status,
                        "pausedBeforeSubmit": res.paused_before_submit,
                        "completedSteps": res.completed_steps,
                        "totalSteps": res.total_steps,
                        "steps": res.steps,
                    })),
                )
                    .into_response(),
                Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
            }
        }
    }
}

#[derive(Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct ListRunsQuery {
    session_id: Option<String>,
    #[serde(default)]
    include_history: bool,
}

async fn list_runs_handler(
    State(state): State<CompanionBridgeState>,
    Query(q): Query<ListRunsQuery>,
) -> impl IntoResponse {
    let sid = q
        .session_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let max_per_session = state
        .config_store()
        .get_config()
        .agent
        .max_agents_per_session
        .clamp(1, crate::desktop::coop::MAX_AGENTS_PER_SESSION_HARD_CAP);
    let (active_runs, lease) = match sid {
        Some(s) => (
            AGENT_RUNNER
                .list_active_runs_for_session(s)
                .into_iter()
                .map(strip_run_screenshots)
                .collect::<Vec<_>>(),
            SESSION_MANAGER.get_session(s).map(|sess| sess.coop().snapshot()),
        ),
        None => (
            AGENT_RUNNER
                .list_active_runs()
                .into_iter()
                .map(strip_run_screenshots)
                .collect::<Vec<_>>(),
            None,
        ),
    };
    let history: Option<Vec<AgentRunState>> = if q.include_history {
        let mut h: Vec<_> = match sid {
            Some(s) => AGENT_RUNNER
                .get_run_history()
                .into_iter()
                .filter(|r| r.session_id == s)
                .take(20)
                .map(strip_run_screenshots)
                .collect(),
            None => AGENT_RUNNER
                .get_run_history()
                .into_iter()
                .take(20)
                .map(strip_run_screenshots)
                .collect(),
        };
        h.truncate(20);
        Some(h)
    } else {
        None
    };

    Json(json!({
        "sessionId": sid,
        "activeRuns": active_runs,
        "history": history,
        "maxAgentsPerSession": max_per_session,
        "lease": lease,
    }))
}

#[derive(Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct GetRunQuery {
    #[serde(default)]
    include_screenshots: bool,
}

async fn get_run_handler(
    Path(run_id): Path<String>,
    Query(q): Query<GetRunQuery>,
) -> Response {
    let found = AGENT_RUNNER
        .list_active_runs()
        .into_iter()
        .find(|r| r.run_id == run_id)
        .or_else(|| AGENT_RUNNER.get_run_by_id(&run_id));
    match found {
        Some(run) => {
            let run = if q.include_screenshots {
                run
            } else {
                strip_run_screenshots(run)
            };
            (StatusCode::OK, Json(json!({ "run": run }))).into_response()
        }
        None => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Agent run not found: {run_id}") })),
        )
            .into_response(),
    }
}

async fn stop_runs_handler(
    headers: HeaderMap,
    raw_body: Result<Json<CompanionStopRunRequest>, JsonRejection>,
) -> Response {
    let body: CompanionStopRunRequest =
        match crate::server::parse_optional_json_body(&headers, raw_body, "Invalid JSON body") {
            Ok(b) => b,
            Err(resp) => return resp,
        };
    if body.all {
        let stopped: Vec<_> = AGENT_RUNNER
            .stop_all_runs()
            .into_iter()
            .map(strip_run_screenshots)
            .collect();
        return Json(json!({ "ok": true, "runs": stopped })).into_response();
    }
    if let Some(ref rid) = body.run_id
        && !rid.trim().is_empty()
    {
        let stopped: Vec<_> = AGENT_RUNNER
            .stop_run_and_children_by_id(rid.trim())
            .into_iter()
            .map(strip_run_screenshots)
            .collect();
        return Json(json!({ "ok": true, "runs": stopped })).into_response();
    }
    if let Some(ref sid) = body.session_id
        && !sid.trim().is_empty()
    {
        let stopped: Vec<_> = AGENT_RUNNER
            .stop_run_for_session(sid.trim())
            .into_iter()
            .map(strip_run_screenshots)
            .collect();
        return Json(json!({ "ok": true, "runs": stopped })).into_response();
    }
    let stopped: Vec<_> = AGENT_RUNNER
        .stop_active_session_runs()
        .into_iter()
        .map(strip_run_screenshots)
        .collect();
    Json(json!({ "ok": true, "runs": stopped })).into_response()
}

async fn list_approvals_handler(State(state): State<CompanionBridgeState>) -> impl IntoResponse {
    let approvals = build_companion_approval_details(state.config_store());
    Json(json!({
        "count": approvals.len(),
        "approvals": approvals,
    }))
}

async fn resolve_approval_handler(
    body: Result<Json<CompanionResolveApprovalRequest>, JsonRejection>,
) -> Response {
    let Json(req) = match body {
        Ok(b) => b,
        Err(JsonRejection::BytesRejection(rej)) => return rej.into_response(),
        Err(err) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": format!("Invalid approval payload: {err}") })),
            )
                .into_response();
        }
    };
    let item_id = req.item_id.trim();
    if item_id.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "itemId is required." })),
        )
            .into_response();
    }
    let session_id = req
        .session_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let ok = match req.kind {
        PendingApprovalKind::AgentStep => {
            AGENT_RUNNER.resolve_approval_for_session(item_id, session_id, req.approved)
        }
        PendingApprovalKind::McpCall => {
            if let Some(sid) = session_id {
                SESSION_MANAGER
                    .get_session(sid)
                    .is_some_and(|s| s.resolve_mcp_approval(item_id, req.approved))
            } else {
                SESSION_MANAGER
                    .list_sessions()
                    .into_iter()
                    .filter_map(|info| SESSION_MANAGER.get_session(&info.id))
                    .any(|s| s.resolve_mcp_approval(item_id, req.approved))
            }
        }
    };
    if ok {
        (StatusCode::OK, Json(json!({ "ok": true }))).into_response()
    } else {
        (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "Pending approval item not found." })),
        )
            .into_response()
    }
}
