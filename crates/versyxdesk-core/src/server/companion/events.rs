//! Multiplexed real-time event streaming (`/companion/v1/events/ws` WebSocket +
//! `/companion/v1/events` SSE fallback) across all live desktop sessions, `THREAD_STORE`,
//! `REGION_WATCHER_MANAGER`, approval queues, and instant Vault Lock / Device Revocation teardown.

use crate::agent::runner::AGENT_RUNNER;
use crate::agent::threads::{THREAD_STORE, ThreadStreamEvent};
use crate::companion::proto::{
    CompanionApprovalDetail, CompanionDisconnectReason, CompanionStreamEvent,
};
use crate::desktop::session_manager::{DesktopSession, SESSION_MANAGER};
use crate::desktop::watchers::REGION_WATCHER_MANAGER;
use crate::server::companion::CompanionBridgeState;
use crate::server::companion::auth::{AuthenticatedCompanionSession, vault_locked_response};
use crate::server::companion::routes::{
    build_companion_approval_details, build_session_summary, strip_run_screenshots,
    strip_step_screenshot,
};
use crate::types::SessionStreamEvent;
use axum::extract::ws::{CloseFrame, Message as WsMessage, WebSocket, WebSocketUpgrade};
use axum::extract::State;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::sse::{Event as SseEvent, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use futures_util::{SinkExt, StreamExt};
use serde_json::json;
use std::collections::HashMap;
use std::convert::Infallible;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{OwnedSemaphorePermit, broadcast, mpsc};
use tokio::task::JoinHandle;

pub const MAX_COMPANION_STREAMS: usize = 16;
const OUTBOUND_QUEUE_CAPACITY: usize = 256;
const TELEMETRY_DROP_THRESHOLD: usize = 64; // drop telemetry if <= 64 free slots remain
const TELEMETRY_MIN_INTERVAL: Duration = Duration::from_secs(1);
const WS_PING_INTERVAL: Duration = Duration::from_secs(20);

struct CompanionStreamGuard {
    state: CompanionBridgeState,
    device_id: String,
    _permit: OwnedSemaphorePermit,
}

impl Drop for CompanionStreamGuard {
    fn drop(&mut self) {
        self.state.auth().decrement_device_stream(&self.device_id);
    }
}

/// RAII guard that aborts a spawned background producer task on drop so disconnected SSE/WS
/// clients never detach or leak Tokio tasks.
struct AbortOnDrop(JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

pub async fn ws_events_handler(
    State(state): State<CompanionBridgeState>,
    session: axum::Extension<AuthenticatedCompanionSession>,
    ws: WebSocketUpgrade,
) -> Response {
    if state.config_store().is_vault_locked() {
        return vault_locked_response();
    }
    let Ok(permit) = state.try_acquire_stream_permit() else {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            axum::Json(json!({
                "error": format!("Maximum concurrent Companion event streams ({MAX_COMPANION_STREAMS}) reached.")
            })),
        )
            .into_response();
    };

    state.auth().increment_device_stream(&session.device_id);
    let guard = CompanionStreamGuard {
        state: state.clone(),
        device_id: session.device_id.clone(),
        _permit: permit,
    };

    ws.max_message_size(64 * 1024)
        .max_frame_size(64 * 1024)
        .on_upgrade(move |socket| run_companion_ws(socket, state, session.0, guard))
        .into_response()
}

pub async fn sse_events_handler(
    State(state): State<CompanionBridgeState>,
    session: axum::Extension<AuthenticatedCompanionSession>,
) -> Response {
    if state.config_store().is_vault_locked() {
        return vault_locked_response();
    }
    let Ok(permit) = state.try_acquire_stream_permit() else {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            axum::Json(json!({
                "error": format!("Maximum concurrent Companion event streams ({MAX_COMPANION_STREAMS}) reached.")
            })),
        )
            .into_response();
    };

    state.auth().increment_device_stream(&session.device_id);
    let guard = CompanionStreamGuard {
        state: state.clone(),
        device_id: session.device_id.clone(),
        _permit: permit,
    };

    let (ev_tx, ev_rx) = mpsc::channel::<CompanionStreamEvent>(OUTBOUND_QUEUE_CAPACITY);
    let producer = AbortOnDrop(tokio::spawn(produce_companion_events(
        state,
        session.0,
        ev_tx,
        false,
    )));

    let stream = futures_util::stream::unfold(
        (ev_rx, guard, producer),
        |(mut rx, guard, producer)| async move {
            let ev = rx.recv().await?;
            let is_disconnect = matches!(ev, CompanionStreamEvent::BridgeDisconnect { .. });
            let json_str = serde_json::to_string(&ev).unwrap_or_else(|_| "{}".to_string());
            let sse = SseEvent::default().event("message").data(json_str);
            if is_disconnect {
                // Close stream right after delivering the terminal disconnect event.
                rx.close();
            }
            Some((Ok::<SseEvent, Infallible>(sse), (rx, guard, producer)))
        },
    );

    let mut resp = Sse::new(stream)
        .keep_alive(
            KeepAlive::new()
                .interval(Duration::from_secs(15))
                .text("keep-alive"),
        )
        .into_response();
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    resp.headers_mut().insert(
        header::HeaderName::from_static("x-accel-buffering"),
        HeaderValue::from_static("no"),
    );
    resp
}

async fn run_companion_ws(
    socket: WebSocket,
    state: CompanionBridgeState,
    session: AuthenticatedCompanionSession,
    _guard: CompanionStreamGuard,
) {
    let (mut ws_tx, mut ws_rx) = socket.split();
    let (ev_tx, mut ev_rx) = mpsc::channel::<CompanionStreamEvent>(OUTBOUND_QUEUE_CAPACITY);

    let _producer = AbortOnDrop(tokio::spawn(produce_companion_events(
        state.clone(),
        session,
        ev_tx,
        true,
    )));

    let mut ping_interval = tokio::time::interval(WS_PING_INTERVAL);
    ping_interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    // Burn first immediate tick.
    ping_interval.tick().await;

    loop {
        tokio::select! {
            biased;
            maybe_ev = ev_rx.recv() => {
                let Some(ev) = maybe_ev else {
                    break;
                };
                let disconnect_reason = match &ev {
                    CompanionStreamEvent::BridgeDisconnect { reason } => Some(*reason),
                    _ => None,
                };
                if let Ok(txt) = serde_json::to_string(&ev)
                    && ws_tx.send(WsMessage::Text(txt.into())).await.is_err()
                {
                    break;
                }
                if let Some(reason) = disconnect_reason {
                    let _ = ws_tx.send(WsMessage::Close(Some(CloseFrame {
                        code: reason.ws_close_code(),
                        reason: reason.close_text().into(),
                    }))).await;
                    let _ = ws_tx.flush().await;
                    break;
                }
            }
            _ = ping_interval.tick() => {
                if ws_tx.send(WsMessage::Ping(Vec::new().into())).await.is_err() {
                    break;
                }
            }
            incoming = ws_rx.next() => {
                match incoming {
                    Some(Ok(WsMessage::Close(_))) | None | Some(Err(_)) => break,
                    Some(Ok(WsMessage::Ping(payload))) => {
                        if ws_tx.send(WsMessage::Pong(payload)).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(_)) => {}
                }
            }
        }
    }
}

fn push_event_priority_aware(
    tx: &mpsc::Sender<CompanionStreamEvent>,
    event: CompanionStreamEvent,
) -> bool {
    if event.is_droppable_telemetry() && tx.capacity() <= TELEMETRY_DROP_THRESHOLD {
        return true;
    }
    match tx.try_send(event) {
        Ok(()) => true,
        Err(mpsc::error::TrySendError::Full(_)) => true, // backpressure drop for lagged client
        Err(mpsc::error::TrySendError::Closed(_)) => false,
    }
}

async fn produce_companion_events(
    state: CompanionBridgeState,
    session: AuthenticatedCompanionSession,
    ev_tx: mpsc::Sender<CompanionStreamEvent>,
    _is_ws: bool,
) {
    let mut disconnect_rx = session.disconnect_rx.clone();
    let mut vault_locked_rx = state.config_store().subscribe_vault_locked();
    let mut sessions_rev_rx = SESSION_MANAGER.subscribe_sessions_revision();
    let mut thread_rx = THREAD_STORE.subscribe_events();

    // Check immediate lock/revocation before emitting initial snapshot (drop watch::Ref before await).
    let initially_locked = *vault_locked_rx.borrow();
    if initially_locked {
        let _ = ev_tx
            .send(CompanionStreamEvent::BridgeDisconnect {
                reason: CompanionDisconnectReason::VaultLocked,
            })
            .await;
        return;
    }
    let initial_disconnect = *disconnect_rx.borrow();
    if let Some(reason) = initial_disconnect {
        let _ = ev_tx
            .send(CompanionStreamEvent::BridgeDisconnect { reason })
            .await;
        return;
    }

    // 1. Send initial `companion_hello` snapshot.
    let hello = CompanionStreamEvent::CompanionHello {
        sessions: SESSION_MANAGER
            .list_sessions()
            .into_iter()
            .filter_map(|info| SESSION_MANAGER.get_session(&info.id))
            .map(|s| build_session_summary(&s))
            .collect(),
        active_runs: AGENT_RUNNER
            .list_active_runs()
            .into_iter()
            .map(strip_run_screenshots)
            .collect(),
        pending_approvals: build_companion_approval_details(state.config_store()),
        recent_alerts: REGION_WATCHER_MANAGER.list_recent_alerts(),
    };
    if ev_tx.send(hello).await.is_err() {
        return;
    }

    // 2. Dynamically fan-in all live `DesktopSession` broadcast streams.
    let mut session_tasks: HashMap<String, AbortOnDrop> = HashMap::new();
    reconcile_session_forwarders(&state, &ev_tx, &mut session_tasks);

    let disconnect_reason = loop {
        tokio::select! {
            biased;
            _ = ev_tx.closed() => break None,
            res = disconnect_rx.changed() => {
                match res {
                    Ok(()) => {
                        if let Some(reason) = *disconnect_rx.borrow() {
                            break Some(reason);
                        }
                    }
                    Err(_) => break Some(CompanionDisconnectReason::BridgeDisabled),
                }
            }
            res = vault_locked_rx.changed() => {
                match res {
                    Ok(()) if *vault_locked_rx.borrow() => {
                        break Some(CompanionDisconnectReason::VaultLocked);
                    }
                    Ok(()) => {}
                    Err(_) => break None,
                }
            }
            res = sessions_rev_rx.changed() => {
                match res {
                    Ok(()) => {
                        reconcile_session_forwarders(&state, &ev_tx, &mut session_tasks);
                        let summaries: Vec<_> = SESSION_MANAGER
                            .list_sessions()
                            .into_iter()
                            .filter_map(|info| SESSION_MANAGER.get_session(&info.id))
                            .map(|s| build_session_summary(&s))
                            .collect();
                        if !push_event_priority_aware(
                            &ev_tx,
                            CompanionStreamEvent::SessionListChanged { sessions: summaries },
                        ) {
                            break None;
                        }
                        let approvals = build_companion_approval_details(state.config_store());
                        if !push_event_priority_aware(
                            &ev_tx,
                            CompanionStreamEvent::ApprovalQueueUpdate { approvals },
                        ) {
                            break None;
                        }
                    }
                    Err(_) => break None,
                }
            }
            ev = thread_rx.recv() => {
                match ev {
                    Ok(ThreadStreamEvent::Updated { thread, latest_message }) => {
                        if !push_event_priority_aware(
                            &ev_tx,
                            CompanionStreamEvent::ThreadUpdated {
                                thread: *thread,
                                latest_message,
                            },
                        ) {
                            break None;
                        }
                    }
                    Ok(ThreadStreamEvent::Deleted { thread_id }) => {
                        if !push_event_priority_aware(
                            &ev_tx,
                            CompanionStreamEvent::ThreadDeleted { thread_id },
                        ) {
                            break None;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => break None,
                }
            }
        }
    };

    session_tasks.clear();

    if let Some(reason) = disconnect_reason {
        let _ = ev_tx
            .send(CompanionStreamEvent::BridgeDisconnect { reason })
            .await;
    }
}

fn reconcile_session_forwarders(
    state: &CompanionBridgeState,
    ev_tx: &mpsc::Sender<CompanionStreamEvent>,
    tasks: &mut HashMap<String, AbortOnDrop>,
) {
    let live: Vec<Arc<DesktopSession>> = SESSION_MANAGER
        .list_sessions()
        .into_iter()
        .filter_map(|info| SESSION_MANAGER.get_session(&info.id))
        .collect();
    let live_ids: std::collections::HashSet<&str> = live.iter().map(|s| s.id.as_str()).collect();

    tasks.retain(|sid, _| live_ids.contains(sid.as_str()));

    for sess in live {
        if tasks.contains_key(&sess.id) {
            continue;
        }
        let sid = sess.id.clone();
        let tx = ev_tx.clone();
        let st = state.clone();
        let handle = AbortOnDrop(tokio::spawn(forward_session_events(st, sess, tx)));
        tasks.insert(sid, handle);
    }
}

async fn forward_session_events(
    state: CompanionBridgeState,
    session: Arc<DesktopSession>,
    ev_tx: mpsc::Sender<CompanionStreamEvent>,
) {
    let mut rx = session.subscribe_events();
    let mut last_telemetry_sent: Option<Instant> = None;
    let mut last_approvals: Vec<CompanionApprovalDetail> =
        build_companion_approval_details(state.config_store());

    let maybe_emit_approvals =
        |last: &mut Vec<CompanionApprovalDetail>,
         state: &CompanionBridgeState,
         tx: &mpsc::Sender<CompanionStreamEvent>| -> bool {
            let next = build_companion_approval_details(state.config_store());
            if *last == next {
                return true;
            }
            *last = next.clone();
            push_event_priority_aware(
                tx,
                CompanionStreamEvent::ApprovalQueueUpdate { approvals: next },
            )
        };

    loop {
        let recv_res = tokio::select! {
            biased;
            _ = ev_tx.closed() => break,
            r = rx.recv() => r,
        };
        match recv_res {
            Ok(evt) => {
                if state.config_store().is_vault_locked() {
                    break;
                }
                match evt {
                    SessionStreamEvent::SessionUpdate { .. } => {
                        let summary = build_session_summary(&session);
                        if !push_event_priority_aware(
                            &ev_tx,
                            CompanionStreamEvent::SessionUpdate {
                                session_id: session.id.clone(),
                                session: Box::new(summary),
                            },
                        ) {
                            break;
                        }
                    }
                    SessionStreamEvent::AgentRunUpdate { run } => {
                        let stripped = strip_run_screenshots(run);
                        if !push_event_priority_aware(
                            &ev_tx,
                            CompanionStreamEvent::AgentRunUpdate {
                                session_id: session.id.clone(),
                                run: Box::new(stripped),
                            },
                        ) {
                            break;
                        }
                        if !maybe_emit_approvals(&mut last_approvals, &state, &ev_tx) {
                            break;
                        }
                    }
                    SessionStreamEvent::AgentStepUpdate { run_id, step } => {
                        let stripped = strip_step_screenshot(step);
                        if !push_event_priority_aware(
                            &ev_tx,
                            CompanionStreamEvent::AgentStepUpdate {
                                session_id: session.id.clone(),
                                run_id,
                                step: Box::new(stripped),
                            },
                        ) {
                            break;
                        }
                        if !maybe_emit_approvals(&mut last_approvals, &state, &ev_tx) {
                            break;
                        }
                    }
                    SessionStreamEvent::AgentLeaseUpdate { session_id, lease } => {
                        if !push_event_priority_aware(
                            &ev_tx,
                            CompanionStreamEvent::AgentLeaseUpdate { session_id, lease },
                        ) {
                            break;
                        }
                    }
                    SessionStreamEvent::CoopBoardUpdate { session_id, board } => {
                        if !push_event_priority_aware(
                            &ev_tx,
                            CompanionStreamEvent::CoopBoardUpdate { session_id, board },
                        ) {
                            break;
                        }
                    }
                    SessionStreamEvent::McpActivity { .. } => {
                        if !maybe_emit_approvals(&mut last_approvals, &state, &ev_tx) {
                            break;
                        }
                    }
                    SessionStreamEvent::RegionWatcherUpdate { watcher } => {
                        if !push_event_priority_aware(
                            &ev_tx,
                            CompanionStreamEvent::RegionWatcherUpdate {
                                session_id: session.id.clone(),
                                watcher,
                            },
                        ) {
                            break;
                        }
                    }
                    SessionStreamEvent::RegionWatcherTriggered { alert } => {
                        if !push_event_priority_aware(
                            &ev_tx,
                            CompanionStreamEvent::RegionWatcherTriggered {
                                session_id: session.id.clone(),
                                alert,
                            },
                        ) {
                            break;
                        }
                    }
                    SessionStreamEvent::TelemetryUpdate { telemetry } => {
                        let now = Instant::now();
                        if last_telemetry_sent
                            .is_some_and(|prev| now.duration_since(prev) < TELEMETRY_MIN_INTERVAL)
                        {
                            continue;
                        }
                        last_telemetry_sent = Some(now);
                        if !push_event_priority_aware(
                            &ev_tx,
                            CompanionStreamEvent::TelemetryUpdate {
                                session_id: session.id.clone(),
                                telemetry,
                            },
                        ) {
                            break;
                        }
                    }
                    // Intentionally exclude raw clipboard contents, files, support chat, etc.
                    _ => {}
                }
            }
            Err(broadcast::error::RecvError::Lagged(_)) => continue,
            Err(broadcast::error::RecvError::Closed) => break,
        }
    }
}
