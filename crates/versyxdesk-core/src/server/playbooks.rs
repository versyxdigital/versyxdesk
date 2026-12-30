use crate::agent::runner::{AGENT_RUNNER, StartAgentRunInput};
use crate::desktop::session_manager::SESSION_MANAGER;
use crate::fleet::{FLEET_DISPATCHER, FleetDispatchError, FleetRunInput};
use crate::playbooks::{
    RenderedPlaybook, UpsertPlaybookInput, render_playbook_for_execution,
};
use crate::store::config::{CONFIG_STORE, PlaybookStoreError};
use crate::types::{ActionSource, AutonomyMode, PlaybookKind, PlaybookParam};
use axum::extract::rejection::JsonRejection;
use axum::extract::{DefaultBodyLimit, Path, Query};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;
use std::collections::HashMap;

const MAX_PLAYBOOK_HTTP_BODY_BYTES: usize = 96 * 1024;

pub fn router() -> Router<()> {
    Router::new()
        .route("/api/playbooks", get(list_playbooks).post(create_playbook))
        .route("/api/playbooks/fleet", get(list_fleet_dispatches))
        .route(
            "/api/playbooks/fleet/{dispatchId}",
            get(get_fleet_dispatch),
        )
        .route(
            "/api/playbooks/fleet/{dispatchId}/cancel",
            post(cancel_fleet_dispatch),
        )
        .route(
            "/api/playbooks/{id}",
            get(get_playbook)
                .put(update_playbook)
                .delete(delete_playbook),
        )
        .route("/api/playbooks/{id}/run", post(run_playbook))
        .route("/api/playbooks/{id}/fleet-run", post(fleet_run_playbook))
        .layer(DefaultBodyLimit::max(MAX_PLAYBOOK_HTTP_BODY_BYTES))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ListPlaybooksQuery {
    host_id: Option<String>,
}

async fn list_playbooks(Query(q): Query<ListPlaybooksQuery>) -> impl IntoResponse {
    let host_filter = q
        .host_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    Json(json!({ "playbooks": CONFIG_STORE.list_playbooks(host_filter) }))
}

async fn get_playbook(Path(id): Path<String>) -> impl IntoResponse {
    match CONFIG_STORE.get_playbook(&id) {
        Some(pb) => (StatusCode::OK, Json(json!({ "playbook": pb }))),
        None => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Playbook not found: {id}") })),
        ),
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PlaybookBody {
    id: Option<String>,
    name: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    host_id: Option<String>,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    params: Vec<PlaybookParam>,
    kind: PlaybookKind,
}

impl PlaybookBody {
    fn into_input(self, id_override: Option<String>) -> UpsertPlaybookInput {
        UpsertPlaybookInput {
            id: id_override.or(self.id),
            name: self.name,
            description: self.description,
            host_id: self.host_id,
            tags: self.tags,
            params: self.params,
            kind: self.kind,
        }
    }
}

fn map_store_error(err: PlaybookStoreError) -> (StatusCode, Json<serde_json::Value>) {
    match err {
        PlaybookStoreError::Conflict(msg) => (StatusCode::CONFLICT, Json(json!({ "error": msg }))),
        PlaybookStoreError::NotFound(msg) => (StatusCode::NOT_FOUND, Json(json!({ "error": msg }))),
        PlaybookStoreError::Invalid(msg) => {
            (StatusCode::BAD_REQUEST, Json(json!({ "error": msg })))
        }
    }
}

async fn create_playbook(Json(body): Json<PlaybookBody>) -> impl IntoResponse {
    match CONFIG_STORE.create_playbook(body.into_input(None)) {
        Ok(pb) => (StatusCode::CREATED, Json(json!({ "playbook": pb }))),
        Err(err) => map_store_error(err),
    }
}

async fn update_playbook(
    Path(id): Path<String>,
    Json(body): Json<PlaybookBody>,
) -> impl IntoResponse {
    match CONFIG_STORE.update_playbook(&id, body.into_input(Some(id.clone()))) {
        Ok(pb) => (StatusCode::OK, Json(json!({ "playbook": pb }))),
        Err(err) => map_store_error(err),
    }
}

async fn delete_playbook(Path(id): Path<String>) -> impl IntoResponse {
    match CONFIG_STORE.delete_playbook(&id) {
        Ok(true) => (StatusCode::OK, Json(json!({ "ok": true }))),
        Ok(false) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Playbook not found: {id}") })),
        ),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))),
    }
}

#[derive(Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct RunPlaybookBody {
    session_id: Option<String>,
    #[serde(default)]
    params: HashMap<String, String>,
    autonomy_mode: Option<AutonomyMode>,
    max_steps: Option<u32>,
    #[serde(default)]
    allow_cross_host: bool,
}

async fn run_playbook(
    Path(id): Path<String>,
    headers: HeaderMap,
    raw_body: Result<Json<RunPlaybookBody>, JsonRejection>,
) -> Response {
    let body: RunPlaybookBody = match super::parse_optional_json_body(
        &headers,
        raw_body,
        "Invalid JSON body",
    ) {
        Ok(parsed) => parsed,
        Err(resp) => return resp,
    };

    let Some(playbook) = CONFIG_STORE.get_playbook(&id) else {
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
    let rendered = match render_playbook_for_execution(&playbook, &body.params) {
        Ok(r) => r,
        Err(e) => return (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
    };

    match rendered {
        RenderedPlaybook::Prompt {
            prompt,
            autonomy_mode,
            max_steps,
            display_summary,
        } => {
            // Only pass `display_goal` when the playbook has secret parameters so normal prompt
            // playbooks attach cleanly to a conversation thread while secret playbooks stay
            // redacted and never persist to `agent-threads.json`.
            let input = StartAgentRunInput {
                session_id: session.id.clone(),
                goal: prompt,
                display_goal: has_secret_param.then_some(display_summary),
                provider: None,
                autonomy_mode: body.autonomy_mode.or(autonomy_mode),
                max_steps: body.max_steps.or(max_steps),
                grid_overlay: None,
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
                            "run": run,
                        })),
                    )
                        .into_response()
                }
                Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
            }
        }
        RenderedPlaybook::ActionSequence {
            steps,
            pause_before_submit,
            settle_ms,
            redact_text_telemetry,
        } => {
            // Execute with `ActionSource::Api` so host guardrails (protected zones & blocked
            // hotkeys) remain strictly enforced without double-gating on MCP approvals, and redact
            // text telemetry/HUD/DVR whenever any `secret: true` parameter was substituted.
            match session
                .execute_playbook_action_sequence(
                    steps,
                    ActionSource::Api,
                    pause_before_submit,
                    settle_ms,
                    false,
                    redact_text_telemetry,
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

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FleetRunPlaybookBody {
    host_ids: Vec<String>,
    #[serde(default)]
    params: HashMap<String, String>,
    autonomy_mode: Option<AutonomyMode>,
    max_steps: Option<u32>,
    connect_timeout_ms: Option<u64>,
    #[serde(default)]
    allow_cross_host: bool,
}

async fn fleet_run_playbook(
    Path(id): Path<String>,
    Json(body): Json<FleetRunPlaybookBody>,
) -> impl IntoResponse {
    let input = FleetRunInput {
        playbook_id: id,
        host_ids: body.host_ids,
        params: body.params,
        autonomy_mode: body.autonomy_mode,
        max_steps: body.max_steps,
        connect_timeout_ms: body.connect_timeout_ms,
        allow_cross_host: body.allow_cross_host,
    };
    match FLEET_DISPATCHER.start_dispatch(input) {
        Ok(dispatch) => (
            StatusCode::ACCEPTED,
            Json(json!({ "ok": true, "dispatch": dispatch })),
        ),
        Err(FleetDispatchError::Locked(msg)) => {
            (StatusCode::LOCKED, Json(json!({ "error": msg })))
        }
        Err(FleetDispatchError::NotFound(msg)) => {
            (StatusCode::NOT_FOUND, Json(json!({ "error": msg })))
        }
        Err(FleetDispatchError::Conflict(msg)) => {
            (StatusCode::CONFLICT, Json(json!({ "error": msg })))
        }
        Err(FleetDispatchError::Invalid(msg)) => {
            (StatusCode::BAD_REQUEST, Json(json!({ "error": msg })))
        }
    }
}

async fn list_fleet_dispatches() -> impl IntoResponse {
    Json(json!({ "dispatches": FLEET_DISPATCHER.list_dispatches() }))
}

async fn get_fleet_dispatch(Path(dispatch_id): Path<String>) -> impl IntoResponse {
    match FLEET_DISPATCHER.get_dispatch(&dispatch_id) {
        Some(dispatch) => (StatusCode::OK, Json(json!({ "dispatch": dispatch }))),
        None => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Fleet dispatch not found: {dispatch_id}") })),
        ),
    }
}

async fn cancel_fleet_dispatch(Path(dispatch_id): Path<String>) -> impl IntoResponse {
    match FLEET_DISPATCHER.cancel_dispatch(&dispatch_id) {
        Some(dispatch) => (
            StatusCode::OK,
            Json(json!({ "ok": true, "dispatch": dispatch })),
        ),
        None => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Fleet dispatch not found: {dispatch_id}") })),
        ),
    }
}
