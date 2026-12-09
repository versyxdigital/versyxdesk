pub mod hosts;
pub mod providers;
pub mod sessions;

use crate::agent::runner::{AGENT_RUNNER, StartAgentRunInput};
use crate::guac::bridge::probe_guacd;
use crate::guac::protocol::{GuacParser, encode_instruction};
use crate::guac::session_manager::SESSION_MANAGER;
use crate::mcp::handle_mcp_json_rpc;
use crate::store::config::CONFIG_STORE;
use crate::types::{AutonomyMode, ProviderId, SessionStreamEvent};
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::Query;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::{Value, json};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use tokio::sync::broadcast;
use tokio::sync::oneshot;
use tower_http::cors::CorsLayer;
use tower_http::services::{ServeDir, ServeFile};

pub fn build_router(web_dist: Option<&Path>) -> Router {
    let mut app = Router::new()
        .route("/api/health", get(health_handler))
        .merge(hosts::router())
        .merge(providers::router())
        .merge(sessions::router())
        .route("/api/agent/run", get(get_agent_run).post(start_agent_run))
        .route("/api/agent/stop", post(stop_agent_run))
        .route("/api/agent/approve", post(approve_agent_step))
        .route(
            "/mcp",
            get(mcp_info_handler)
                .post(mcp_post_handler)
                .delete(mcp_delete_handler),
        )
        .route("/ws/guac", get(ws_guac_handler))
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

    app.layer(CorsLayer::permissive())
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
    let g_cfg = CONFIG_STORE.get_guacd_config();
    let probe = probe_guacd(&g_cfg.host, g_cfg.port, 1200).await;
    let active_sessions = SESSION_MANAGER.list_sessions().len();
    let active_agent_run = AGENT_RUNNER.get_active_run();
    Json(json!({
        "ok": true,
        "engine": "rust",
        "version": crate::core_version(),
        "guacd": {
            "reachable": probe.reachable,
            "host": g_cfg.host,
            "port": g_cfg.port,
            "error": probe.error,
        },
        "activeSessions": active_sessions,
        "activeAgentRun": active_agent_run,
    }))
}

async fn get_agent_run() -> impl IntoResponse {
    Json(json!({
        "activeRun": AGENT_RUNNER.get_active_run(),
        "history": AGENT_RUNNER.get_run_history(),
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
        provider: body.provider,
        autonomy_mode: body.autonomy_mode,
        max_steps: body.max_steps,
        grid_overlay: body.grid_overlay,
    }) {
        Ok(run) => (StatusCode::ACCEPTED, Json(json!({ "run": run }))),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))),
    }
}

async fn stop_agent_run() -> impl IntoResponse {
    let stopped = AGENT_RUNNER.stop_run();
    Json(json!({ "ok": true, "run": stopped }))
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

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct McpQuery {
    session_id: Option<String>,
}

async fn mcp_info_handler() -> impl IntoResponse {
    Json(json!({
        "name": "agentguac",
        "version": crate::core_version(),
        "transport": "streamable-http",
        "protocolVersion": "2024-11-05",
        "tools": 16,
    }))
}

async fn mcp_delete_handler() -> StatusCode {
    StatusCode::NO_CONTENT
}

async fn mcp_post_handler(
    headers: HeaderMap,
    Query(q): Query<McpQuery>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    let header_session = headers
        .get("x-agentguac-session")
        .and_then(|v| v.to_str().ok());
    let query_session = q.session_id.as_deref();

    if let Some(arr) = body.as_array() {
        let mut responses = Vec::new();
        for item in arr {
            if let Some(resp) = handle_mcp_json_rpc(item, header_session, query_session).await {
                responses.push(resp);
            }
        }
        if responses.is_empty() {
            return StatusCode::NO_CONTENT.into_response();
        }
        return (StatusCode::OK, Json(Value::Array(responses))).into_response();
    }

    match handle_mcp_json_rpc(&body, header_session, query_session).await {
        Some(resp) => (StatusCode::OK, Json(resp)).into_response(),
        None => StatusCode::NO_CONTENT.into_response(),
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct WsSessionQuery {
    session_id: String,
}

async fn ws_guac_handler(
    ws: WebSocketUpgrade,
    Query(q): Query<WsSessionQuery>,
) -> impl IntoResponse {
    let Some(session) = SESSION_MANAGER.get_session(&q.session_id) else {
        return (StatusCode::NOT_FOUND, "Session not found").into_response();
    };

    ws.protocols(["guacamole"])
        .on_upgrade(move |socket| handle_guac_ws(socket, session))
        .into_response()
}

async fn handle_guac_ws(socket: WebSocket, session: std::sync::Arc<crate::guac::session_manager::GuacSession>) {
    let (mut ws_tx, mut ws_rx) = socket.split();
    let (mut out_rx, _in_tx, _drop_guard) = session.attach_guac_tunnel();

    let send_task = tokio::spawn(async move {
        while let Some(instr) = out_rx.recv().await {
            if ws_tx.send(Message::Text(instr.into())).await.is_err() {
                break;
            }
        }
    });

    let mut parser = GuacParser::new();
    while let Some(Ok(msg)) = ws_rx.next().await {
        match msg {
            Message::Text(txt) => {
                let instructions = parser.receive(txt.as_str());
                for instr in instructions {
                    // Internal ping echo parity with TS server
                    if instr.opcode.is_empty() && instr.args.first().map(String::as_str) == Some("ping") {
                        let args: Vec<&str> = instr.args.iter().map(String::as_str).collect();
                        let echo = encode_instruction("", &args);
                        session.send_to_browser(&echo);
                    } else {
                        session.forward_raw_to_target(&instr.raw);
                    }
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

    ws.on_upgrade(move |socket| handle_events_ws(socket, session))
        .into_response()
}

async fn handle_events_ws(
    socket: WebSocket,
    session: std::sync::Arc<crate::guac::session_manager::GuacSession>,
) {
    let (mut ws_tx, mut ws_rx) = socket.split();
    let mut rx = session.subscribe_events();

    // Send initial state snapshot
    let initial = [
        SessionStreamEvent::SessionUpdate {
            session: session.get_info(),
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
    if let Some(run) = AGENT_RUNNER.get_active_run()
        && run.session_id == session.id {
            let evt = SessionStreamEvent::AgentRunUpdate { run };
            if let Ok(txt) = serde_json::to_string(&evt)
                && ws_tx.send(Message::Text(txt.into())).await.is_err() {
                    return;
                }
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
