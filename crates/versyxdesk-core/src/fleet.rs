//! Multi-Host Fleet Playbook Dispatcher (strictly human-only: GPUI + local REST API; NEVER MCP).
//!
//! Fans out a saved or built-in Playbook (`Prompt` or deterministic `ActionSequence`) concurrently
//! across operator-selected saved hosts in `CONFIG_STORE`, reusing connected sessions or
//! auto-connecting on demand without hijacking the active viewport tab.
//!
//! Security & privacy invariants:
//! - Strictly validates every target `host_id` against `CONFIG_STORE` (never accepts arbitrary
//!   hostnames, ports, or inline credentials) and honors `ui.show_sandbox`.
//! - Fails closed while the Security Vault is locked.
//! - Caps fan-out at `MAX_CONCURRENT_SESSIONS` (16).
//! - Renders parameters once via `render_playbook_for_execution` before spawning target tasks and
//!   NEVER persists plaintext `secret: true` parameter values in dispatch status or history.

use crate::agent::runner::{AGENT_RUNNER, StartAgentRunInput};
use crate::desktop::session_manager::{MAX_CONCURRENT_SESSIONS, SESSION_MANAGER};
use crate::playbooks::{RenderedPlaybook, render_playbook_for_execution};
use crate::store::config::{CONFIG_STORE, ConfigStore};
use crate::types::{
    ActionSource, AgentRunStatus, AutonomyMode, FleetDispatchRun, FleetDispatchStatus,
    FleetTargetState, FleetTargetStatus, HostProtocol,
};
use chrono::Utc;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::watch;

pub const MAX_FLEET_TARGETS: usize = MAX_CONCURRENT_SESSIONS;
pub const MAX_CONCURRENT_FLEET_DISPATCHES: usize = 4;
const MAX_FLEET_HISTORY: usize = 24;
const DEFAULT_CONNECT_TIMEOUT_MS: u64 = 15_000;
const MIN_CONNECT_TIMEOUT_MS: u64 = 3_000;
const MAX_CONNECT_TIMEOUT_MS: u64 = 60_000;

#[derive(Debug, Clone)]
pub struct FleetRunInput {
    pub playbook_id: String,
    pub host_ids: Vec<String>,
    pub params: HashMap<String, String>,
    pub autonomy_mode: Option<AutonomyMode>,
    pub max_steps: Option<u32>,
    pub connect_timeout_ms: Option<u64>,
    pub allow_cross_host: bool,
}

#[derive(Debug, Clone)]
pub enum FleetDispatchError {
    Locked(String),
    NotFound(String),
    Conflict(String),
    Invalid(String),
}

impl std::fmt::Display for FleetDispatchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Locked(m) | Self::NotFound(m) | Self::Conflict(m) | Self::Invalid(m) => {
                f.write_str(m)
            }
        }
    }
}

impl std::error::Error for FleetDispatchError {}

struct ActiveFleetEntry {
    run: FleetDispatchRun,
    cancel_tx: Option<watch::Sender<bool>>,
}

pub struct FleetDispatcher {
    /// Ordered newest-first list of active and recent fleet dispatches (bounded to `MAX_FLEET_HISTORY`).
    dispatches: Mutex<Vec<ActiveFleetEntry>>,
    revision: AtomicU64,
}

#[derive(Debug)]
struct ValidatedFleetRequest {
    playbook: crate::types::Playbook,
    resolved_hosts: Vec<(String, String)>,
    rendered: RenderedPlaybook,
}

impl FleetDispatcher {
    pub fn new() -> Self {
        Self {
            dispatches: Mutex::new(Vec::new()),
            revision: AtomicU64::new(1),
        }
    }

    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }

    fn bump_revision(&self) {
        self.revision.fetch_add(1, Ordering::Release);
    }

    fn prune_history_locked(list: &mut Vec<ActiveFleetEntry>) {
        let mut i = list.len();
        while list.len() > MAX_FLEET_HISTORY && i > 0 {
            i -= 1;
            if list[i].run.status != FleetDispatchStatus::Running {
                list.remove(i);
            }
        }
    }

    /// Dismisses a finished (non-Running) Fleet dispatch from the recent history list.
    pub fn dismiss_dispatch(&self, dispatch_id: &str) -> bool {
        let mut list = self.dispatches.lock().unwrap();
        if let Some(pos) = list.iter().position(|e| {
            e.run.dispatch_id == dispatch_id && e.run.status != FleetDispatchStatus::Running
        }) {
            list.remove(pos);
            drop(list);
            self.bump_revision();
            true
        } else {
            false
        }
    }

    pub fn list_dispatches(&self) -> Vec<FleetDispatchRun> {
        self.dispatches
            .lock()
            .unwrap()
            .iter()
            .map(|e| e.run.clone())
            .collect()
    }

    pub fn get_dispatch(&self, dispatch_id: &str) -> Option<FleetDispatchRun> {
        self.dispatches
            .lock()
            .unwrap()
            .iter()
            .find(|e| e.run.dispatch_id == dispatch_id)
            .map(|e| e.run.clone())
    }

    fn validate_fleet_request(
        input: &FleetRunInput,
        store: &ConfigStore,
    ) -> Result<ValidatedFleetRequest, FleetDispatchError> {
        if store.is_vault_locked() {
            return Err(FleetDispatchError::Locked(
                "Unlock the Security Vault before starting a Fleet Playbook dispatch.".into(),
            ));
        }

        let Some(playbook) = store.get_playbook(&input.playbook_id) else {
            return Err(FleetDispatchError::NotFound(format!(
                "Playbook not found: {}",
                input.playbook_id
            )));
        };

        // Deduplicate & validate target host IDs strictly against saved hosts
        let show_sandbox = store.get_ui_preferences().show_sandbox;
        let mut seen = HashSet::new();
        let mut resolved_hosts: Vec<(String, String)> = Vec::new();
        for raw_id in &input.host_ids {
            let hid = raw_id.trim();
            if hid.is_empty() || !seen.insert(hid.to_string()) {
                continue;
            }
            let Some(host) = store.get_host(hid) else {
                return Err(FleetDispatchError::Invalid(format!(
                    "Unknown target host id \"{hid}\" — Fleet dispatch only targets saved hosts."
                )));
            };
            if host.protocol == HostProtocol::Sandbox && !show_sandbox {
                return Err(FleetDispatchError::Invalid(
                    "Built-in Windows 11 Sandbox is hidden in preferences.".into(),
                ));
            }
            resolved_hosts.push((host.id, host.name));
        }

        if resolved_hosts.is_empty() {
            return Err(FleetDispatchError::Invalid(
                "Select at least one saved Windows target for Fleet dispatch.".into(),
            ));
        }
        if resolved_hosts.len() > MAX_FLEET_TARGETS {
            return Err(FleetDispatchError::Invalid(format!(
                "Fleet dispatch supports at most {MAX_FLEET_TARGETS} targets at once."
            )));
        }

        if let Some(ref scoped_hid) = playbook.host_id
            && !input.allow_cross_host
            && resolved_hosts.iter().any(|(hid, _)| hid != scoped_hid)
        {
            return Err(FleetDispatchError::Conflict(format!(
                "Playbook \"{}\" is scoped to host \"{}\". Pass allowCrossHost: true to dispatch across multiple hosts.",
                playbook.name, scoped_hid
            )));
        }

        // Validate & render parameters ONCE up front (never stores plaintext secrets in FleetDispatchRun)
        let rendered = render_playbook_for_execution(&playbook, &input.params)
            .map_err(FleetDispatchError::Invalid)?;

        Ok(ValidatedFleetRequest {
            playbook,
            resolved_hosts,
            rendered,
        })
    }

    /// Starts a concurrent multi-host Fleet Playbook dispatch.
    pub fn start_dispatch(
        &self,
        input: FleetRunInput,
    ) -> Result<FleetDispatchRun, FleetDispatchError> {
        let ValidatedFleetRequest {
            playbook,
            resolved_hosts,
            rendered,
        } = Self::validate_fleet_request(&input, &CONFIG_STORE)?;

        let (kind_str, display_summary, total_steps_hint) = match &rendered {
            RenderedPlaybook::Prompt {
                display_summary, ..
            } => ("prompt".to_string(), display_summary.clone(), None),
            RenderedPlaybook::ActionSequence {
                steps,
                redact_text_telemetry,
                ..
            } => (
                "action_sequence".to_string(),
                if *redact_text_telemetry {
                    format!(
                        "{} action step{} (secret params redacted)",
                        steps.len(),
                        if steps.len() == 1 { "" } else { "s" }
                    )
                } else {
                    format!(
                        "{} action step{}",
                        steps.len(),
                        if steps.len() == 1 { "" } else { "s" }
                    )
                },
                Some(steps.len()),
            ),
        };

        let dispatch_id = format!("fleet-{}", &uuid::Uuid::new_v4().to_string()[..8]);
        let started_at = Utc::now().to_rfc3339();
        let targets: Vec<FleetTargetStatus> = resolved_hosts
            .iter()
            .map(|(hid, hname)| FleetTargetStatus {
                host_id: hid.clone(),
                host_name: hname.clone(),
                session_id: None,
                run_id: None,
                state: FleetTargetState::Queued,
                message: "Queued".into(),
                completed_steps: None,
                total_steps: total_steps_hint,
                started_at: None,
                ended_at: None,
            })
            .collect();

        let dispatch = FleetDispatchRun {
            dispatch_id: dispatch_id.clone(),
            playbook_id: playbook.id.clone(),
            playbook_name: playbook.name.clone(),
            kind: kind_str,
            status: FleetDispatchStatus::Running,
            started_at,
            ended_at: None,
            display_summary,
            targets,
        };

        let (cancel_tx, cancel_rx) = watch::channel(false);
        {
            let mut list = self.dispatches.lock().unwrap();
            let active_count = list
                .iter()
                .filter(|e| e.run.status == FleetDispatchStatus::Running)
                .count();
            if active_count >= MAX_CONCURRENT_FLEET_DISPATCHES {
                return Err(FleetDispatchError::Conflict(format!(
                    "At most {MAX_CONCURRENT_FLEET_DISPATCHES} Fleet Playbook dispatches can run concurrently. Wait for or cancel an active dispatch first."
                )));
            }
            list.insert(
                0,
                ActiveFleetEntry {
                    run: dispatch.clone(),
                    cancel_tx: Some(cancel_tx),
                },
            );
            Self::prune_history_locked(&mut list);
        }
        self.bump_revision();

        let connect_timeout_ms = input
            .connect_timeout_ms
            .unwrap_or(DEFAULT_CONNECT_TIMEOUT_MS)
            .clamp(MIN_CONNECT_TIMEOUT_MS, MAX_CONNECT_TIMEOUT_MS);
        let autonomy_override = input.autonomy_mode;
        let max_steps_override = input.max_steps;
        let dispatch_id_bg = dispatch_id.clone();

        tokio::spawn(async move {
            let mut join_set = tokio::task::JoinSet::new();
            for (host_id, host_name) in resolved_hosts {
                let d_id = dispatch_id_bg.clone();
                let rendered_clone = rendered.clone();
                let c_rx = cancel_rx.clone();
                join_set.spawn(async move {
                    run_single_fleet_target(
                        d_id,
                        host_id,
                        host_name,
                        rendered_clone,
                        autonomy_override,
                        max_steps_override,
                        connect_timeout_ms,
                        c_rx,
                    )
                    .await;
                });
            }
            while join_set.join_next().await.is_some() {}
            FLEET_DISPATCHER.finalize_dispatch(&dispatch_id_bg, *cancel_rx.borrow());
        });

        Ok(dispatch)
    }

    pub fn cancel_dispatch(&self, dispatch_id: &str) -> Option<FleetDispatchRun> {
        let mut list = self.dispatches.lock().unwrap();
        let entry = list
            .iter_mut()
            .find(|e| e.run.dispatch_id == dispatch_id)?;
        if let Some(ref tx) = entry.cancel_tx {
            let _ = tx.send(true);
        }
        // Immediately stop any active Prompt agent runs owned by this dispatch
        let run_ids: Vec<String> = entry
            .run
            .targets
            .iter()
            .filter_map(|t| t.run_id.clone())
            .collect();
        let snapshot = entry.run.clone();
        drop(list);

        for rid in run_ids {
            AGENT_RUNNER.stop_run_by_id(&rid);
        }
        self.bump_revision();
        Some(snapshot)
    }

    pub fn cancel_all(&self) {
        let ids: Vec<String> = self
            .dispatches
            .lock()
            .unwrap()
            .iter()
            .filter(|e| e.run.status == FleetDispatchStatus::Running)
            .map(|e| e.run.dispatch_id.clone())
            .collect();
        for id in ids {
            let _ = self.cancel_dispatch(&id);
        }
    }

    fn update_target<F>(&self, dispatch_id: &str, host_id: &str, f: F)
    where
        F: FnOnce(&mut FleetTargetStatus),
    {
        let mut list = self.dispatches.lock().unwrap();
        let mut updated = false;
        if let Some(entry) = list
            .iter_mut()
            .find(|e| e.run.dispatch_id == dispatch_id)
            && let Some(target) = entry.run.targets.iter_mut().find(|t| t.host_id == host_id)
        {
            let before = target.clone();
            f(target);
            updated = *target != before;
        }
        drop(list);
        if updated {
            self.bump_revision();
        }
    }

    fn finalize_dispatch(&self, dispatch_id: &str, was_cancelled: bool) {
        let mut list = self.dispatches.lock().unwrap();
        let mut finalized = false;
        if let Some(entry) = list
            .iter_mut()
            .find(|e| e.run.dispatch_id == dispatch_id)
        {
            entry.cancel_tx = None;
            let now = Utc::now().to_rfc3339();
            entry.run.ended_at = Some(now.clone());

            let mut succeeded = 0usize;
            let mut failed = 0usize;
            let mut cancelled = 0usize;
            for t in &mut entry.run.targets {
                if matches!(
                    t.state,
                    FleetTargetState::Queued
                        | FleetTargetState::Connecting
                        | FleetTargetState::Running
                        | FleetTargetState::AwaitingApproval
                ) {
                    t.state = if was_cancelled {
                        FleetTargetState::Cancelled
                    } else {
                        FleetTargetState::Failed
                    };
                    t.ended_at = Some(now.clone());
                }
                match t.state {
                    FleetTargetState::Completed | FleetTargetState::PausedBeforeSubmit => {
                        succeeded += 1;
                    }
                    FleetTargetState::Cancelled => cancelled += 1,
                    _ => failed += 1,
                }
            }

            let total = entry.run.targets.len();
            entry.run.status = if (was_cancelled && cancelled > 0) || (total > 0 && cancelled == total)
            {
                FleetDispatchStatus::Cancelled
            } else if succeeded == total {
                FleetDispatchStatus::Completed
            } else if failed == total {
                FleetDispatchStatus::Failed
            } else {
                FleetDispatchStatus::PartialFailure
            };
            finalized = true;
        }
        Self::prune_history_locked(&mut list);
        drop(list);
        if finalized {
            self.bump_revision();
        }
    }
}

impl Default for FleetDispatcher {
    fn default() -> Self {
        Self::new()
    }
}

pub static FLEET_DISPATCHER: LazyLock<FleetDispatcher> = LazyLock::new(FleetDispatcher::new);

#[allow(clippy::too_many_arguments)]
async fn run_single_fleet_target(
    dispatch_id: String,
    host_id: String,
    _host_name: String,
    rendered: RenderedPlaybook,
    autonomy_override: Option<AutonomyMode>,
    max_steps_override: Option<u32>,
    connect_timeout_ms: u64,
    mut cancel_rx: watch::Receiver<bool>,
) {
    if *cancel_rx.borrow() {
        FLEET_DISPATCHER.update_target(&dispatch_id, &host_id, |t| {
            t.state = FleetTargetState::Cancelled;
            t.message = "Cancelled before start".into();
            t.ended_at = Some(Utc::now().to_rfc3339());
        });
        return;
    }

    FLEET_DISPATCHER.update_target(&dispatch_id, &host_id, |t| {
        t.state = FleetTargetState::Connecting;
        t.started_at = Some(Utc::now().to_rfc3339());
        t.message = "Connecting session…".into();
    });

    // Fail closed if the Security Vault was locked between dispatch creation and worker start
    if CONFIG_STORE.is_vault_locked() {
        FLEET_DISPATCHER.update_target(&dispatch_id, &host_id, |t| {
            t.state = FleetTargetState::Cancelled;
            t.message = "Cancelled — Security Vault locked".into();
            t.ended_at = Some(Utc::now().to_rfc3339());
        });
        return;
    }

    // Reuse an existing non-disposed session for this host (preferring active/connected/connecting
    // sessions to avoid duplicate Knock prompts); otherwise open one without stealing active tab
    // focus (`activate = false`).
    let existing = SESSION_MANAGER.find_session_by_host_id(&host_id);

    let (session, created_new) = match existing {
        Some(sess) => (sess, false),
        None => {
            if *cancel_rx.borrow() || CONFIG_STORE.is_vault_locked() {
                FLEET_DISPATCHER.update_target(&dispatch_id, &host_id, |t| {
                    t.state = FleetTargetState::Cancelled;
                    t.message = "Cancelled before connecting".into();
                    t.ended_at = Some(Utc::now().to_rfc3339());
                });
                return;
            }
            match SESSION_MANAGER.create_session_with_options(&host_id, None, None, false) {
                Ok(sess) => (sess, true),
                Err(err) => {
                    FLEET_DISPATCHER.update_target(&dispatch_id, &host_id, |t| {
                        t.state = FleetTargetState::Failed;
                        t.message = err;
                        t.ended_at = Some(Utc::now().to_rfc3339());
                    });
                    return;
                }
            }
        }
    };

    let sid = session.id.clone();
    FLEET_DISPATCHER.update_target(&dispatch_id, &host_id, |t| {
        t.session_id = Some(sid.clone());
    });

    // Wait for liveness + first frame (respecting cancel, Vault lock, fatal errors, and Knock-to-Connect)
    let started = Instant::now();
    let max_deadline = started + Duration::from_millis(MAX_CONNECT_TIMEOUT_MS);
    let mut deadline = started + Duration::from_millis(connect_timeout_ms);
    loop {
        if *cancel_rx.borrow() || CONFIG_STORE.is_vault_locked() {
            if created_new {
                SESSION_MANAGER.delete_session(&sid);
            }
            FLEET_DISPATCHER.update_target(&dispatch_id, &host_id, |t| {
                t.state = FleetTargetState::Cancelled;
                t.message = if CONFIG_STORE.is_vault_locked() {
                    "Cancelled — Security Vault locked".into()
                } else {
                    "Cancelled while connecting".into()
                };
                t.ended_at = Some(Utc::now().to_rfc3339());
            });
            return;
        }
        if session.is_disposed() {
            FLEET_DISPATCHER.update_target(&dispatch_id, &host_id, |t| {
                t.state = FleetTargetState::Failed;
                t.message = "Session was closed before connecting".into();
                t.ended_at = Some(Utc::now().to_rfc3339());
            });
            return;
        }
        let (info, connecting, last_error) = session.info_with_connection_status();
        if info.connected && (info.headless_ready || session.is_sandbox()) {
            break;
        }
        if let Some(ref pending) = info.approval_pending {
            let now_ms = Utc::now().timestamp_millis();
            if pending.expires_at_ms > now_ms {
                let extra_ms = (pending.expires_at_ms - now_ms) as u64 + 2_000;
                let knock_deadline = (Instant::now() + Duration::from_millis(extra_ms)).min(max_deadline);
                if knock_deadline > deadline {
                    deadline = knock_deadline;
                }
            }
            FLEET_DISPATCHER.update_target(&dispatch_id, &host_id, |t| {
                t.message = "Waiting for host Knock approval…".into();
            });
        } else if !info.connected && !connecting && info.reconnect.is_none() {
            // Fast-fail on immediate connection error (wrong token, TLS pin mismatch, Knock denied, etc.)
            if created_new {
                SESSION_MANAGER.delete_session(&sid);
            }
            let err_msg = last_error
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "Connection failed before ready".into());
            FLEET_DISPATCHER.update_target(&dispatch_id, &host_id, |t| {
                t.state = FleetTargetState::Failed;
                t.message = err_msg.chars().take(240).collect();
                t.ended_at = Some(Utc::now().to_rfc3339());
            });
            return;
        }
        if Instant::now() >= deadline {
            if created_new {
                SESSION_MANAGER.delete_session(&sid);
            }
            FLEET_DISPATCHER.update_target(&dispatch_id, &host_id, |t| {
                t.state = FleetTargetState::Failed;
                t.message = format!(
                    "Timed out connecting after {}s",
                    started.elapsed().as_secs().max(1)
                );
                t.ended_at = Some(Utc::now().to_rfc3339());
            });
            return;
        }
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_millis(120)) => {}
            _ = cancel_rx.changed() => {}
        }
    }

    if *cancel_rx.borrow() || CONFIG_STORE.is_vault_locked() {
        if created_new {
            SESSION_MANAGER.delete_session(&sid);
        }
        FLEET_DISPATCHER.update_target(&dispatch_id, &host_id, |t| {
            t.state = FleetTargetState::Cancelled;
            t.message = "Cancelled".into();
            t.ended_at = Some(Utc::now().to_rfc3339());
        });
        return;
    }

    FLEET_DISPATCHER.update_target(&dispatch_id, &host_id, |t| {
        t.state = FleetTargetState::Running;
        t.message = "Executing playbook…".into();
    });

    match rendered {
        RenderedPlaybook::Prompt {
            prompt,
            autonomy_mode,
            max_steps,
            display_summary,
        } => {
            let start_res = AGENT_RUNNER.start_run(StartAgentRunInput {
                session_id: sid.clone(),
                goal: prompt,
                display_goal: Some(display_summary),
                provider: None,
                autonomy_mode: autonomy_override.or(autonomy_mode),
                max_steps: max_steps_override.or(max_steps),
                grid_overlay: None,
                skip_thread: true,
                ..Default::default()
            });
            let run = match start_res {
                Ok(r) => r,
                Err(err) => {
                    FLEET_DISPATCHER.update_target(&dispatch_id, &host_id, |t| {
                        t.state = FleetTargetState::Failed;
                        t.message = err;
                        t.ended_at = Some(Utc::now().to_rfc3339());
                    });
                    return;
                }
            };
            let run_id = run.run_id.clone();
            FLEET_DISPATCHER.update_target(&dispatch_id, &host_id, |t| {
                t.run_id = Some(run_id.clone());
                t.message = "AI agent running…".into();
            });

            loop {
                if *cancel_rx.borrow() {
                    AGENT_RUNNER.stop_run_by_id(&run_id);
                    FLEET_DISPATCHER.update_target(&dispatch_id, &host_id, |t| {
                        t.state = FleetTargetState::Cancelled;
                        t.message = "Stopped by fleet cancel".into();
                        t.ended_at = Some(Utc::now().to_rfc3339());
                    });
                    return;
                }
                if let Some(cur) = AGENT_RUNNER.get_run_by_id(&run_id) {
                    let completed_count = cur.steps.len();
                    match cur.status {
                        AgentRunStatus::Running | AgentRunStatus::Paused => {
                            FLEET_DISPATCHER.update_target(&dispatch_id, &host_id, |t| {
                                t.state = FleetTargetState::Running;
                                t.completed_steps = Some(completed_count);
                                t.message = format!("AI running (step {completed_count})…");
                            });
                        }
                        AgentRunStatus::AwaitingApproval => {
                            FLEET_DISPATCHER.update_target(&dispatch_id, &host_id, |t| {
                                t.state = FleetTargetState::AwaitingApproval;
                                t.completed_steps = Some(completed_count);
                                t.message = "Awaiting Co-Pilot approval".into();
                            });
                        }
                        AgentRunStatus::Completed => {
                            FLEET_DISPATCHER.update_target(&dispatch_id, &host_id, |t| {
                                t.state = FleetTargetState::Completed;
                                t.completed_steps = Some(completed_count);
                                t.message = cur
                                    .final_summary
                                    .unwrap_or_else(|| "Completed".into())
                                    .chars()
                                    .take(240)
                                    .collect();
                                t.ended_at = Some(Utc::now().to_rfc3339());
                            });
                            return;
                        }
                        AgentRunStatus::Stopped => {
                            FLEET_DISPATCHER.update_target(&dispatch_id, &host_id, |t| {
                                t.state = FleetTargetState::Cancelled;
                                t.completed_steps = Some(completed_count);
                                t.message = "Stopped".into();
                                t.ended_at = Some(Utc::now().to_rfc3339());
                            });
                            return;
                        }
                        AgentRunStatus::Error => {
                            FLEET_DISPATCHER.update_target(&dispatch_id, &host_id, |t| {
                                t.state = FleetTargetState::Failed;
                                t.completed_steps = Some(completed_count);
                                t.message = cur
                                    .error
                                    .unwrap_or_else(|| "Agent run failed".into())
                                    .chars()
                                    .take(240)
                                    .collect();
                                t.ended_at = Some(Utc::now().to_rfc3339());
                            });
                            return;
                        }
                    }
                } else {
                    FLEET_DISPATCHER.update_target(&dispatch_id, &host_id, |t| {
                        t.state = FleetTargetState::Failed;
                        t.message = "Agent run disappeared unexpectedly".into();
                        t.ended_at = Some(Utc::now().to_rfc3339());
                    });
                    return;
                }
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_millis(150)) => {}
                    _ = cancel_rx.changed() => {}
                }
            }
        }
        RenderedPlaybook::ActionSequence {
            steps,
            pause_before_submit,
            settle_ms,
            redact_text_telemetry,
        } => {
            let total_steps = steps.len();
            let exec_fut = session.execute_playbook_action_sequence(
                steps,
                ActionSource::Api,
                pause_before_submit,
                settle_ms,
                false,
                redact_text_telemetry,
            );
            let outcome = tokio::select! {
                res = exec_fut => Some(res),
                _ = async {
                    loop {
                        if *cancel_rx.borrow() {
                            break;
                        }
                        if cancel_rx.changed().await.is_err() {
                            std::future::pending::<()>().await;
                        }
                    }
                } => None,
            };

            match outcome {
                None => {
                    FLEET_DISPATCHER.update_target(&dispatch_id, &host_id, |t| {
                        t.state = FleetTargetState::Cancelled;
                        t.message = "Cancelled during sequence".into();
                        t.ended_at = Some(Utc::now().to_rfc3339());
                    });
                }
                Some(Ok(res)) => {
                    FLEET_DISPATCHER.update_target(&dispatch_id, &host_id, |t| {
                        t.completed_steps = Some(res.completed_steps);
                        t.total_steps = Some(res.total_steps);
                        if res.paused_before_submit {
                            t.state = FleetTargetState::PausedBeforeSubmit;
                            t.message = format!(
                                "Paused before submit ({}/{} steps)",
                                res.completed_steps, res.total_steps
                            );
                        } else if res.ok {
                            t.state = FleetTargetState::Completed;
                            t.message = format!(
                                "Completed {}/{} steps",
                                res.completed_steps, res.total_steps
                            );
                        } else {
                            t.state = FleetTargetState::Failed;
                            let first_err = res
                                .steps
                                .iter()
                                .find_map(|s| s.error.clone())
                                .unwrap_or_else(|| format!("Status: {:?}", res.status));
                            t.message = first_err.chars().take(240).collect();
                        }
                        t.ended_at = Some(Utc::now().to_rfc3339());
                    });
                }
                Some(Err(err)) => {
                    FLEET_DISPATCHER.update_target(&dispatch_id, &host_id, |t| {
                        t.completed_steps = Some(0);
                        t.total_steps = Some(total_steps);
                        t.state = FleetTargetState::Failed;
                        t.message = err.chars().take(240).collect();
                        t.ended_at = Some(Utc::now().to_rfc3339());
                    });
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fleet_rejects_empty_and_unknown_targets() {
        let disp = FleetDispatcher::new();
        let err = disp
            .start_dispatch(FleetRunInput {
                playbook_id: "builtin-inspect-desktop".into(),
                host_ids: vec![],
                params: HashMap::new(),
                autonomy_mode: None,
                max_steps: None,
                connect_timeout_ms: None,
                allow_cross_host: false,
            })
            .unwrap_err();
        assert!(matches!(err, FleetDispatchError::Invalid(_)));

        let err2 = disp
            .start_dispatch(FleetRunInput {
                playbook_id: "builtin-inspect-desktop".into(),
                host_ids: vec!["does-not-exist-999".into()],
                params: HashMap::new(),
                autonomy_mode: None,
                max_steps: None,
                connect_timeout_ms: None,
                allow_cross_host: false,
            })
            .unwrap_err();
        assert!(matches!(err2, FleetDispatchError::Invalid(_)));
    }

    #[test]
    fn fleet_rejects_unknown_playbook() {
        let disp = FleetDispatcher::new();
        let err = disp
            .start_dispatch(FleetRunInput {
                playbook_id: "no-such-playbook-id".into(),
                host_ids: vec!["sandbox-win11".into()],
                params: HashMap::new(),
                autonomy_mode: None,
                max_steps: None,
                connect_timeout_ms: None,
                allow_cross_host: false,
            })
            .unwrap_err();
        assert!(matches!(err, FleetDispatchError::NotFound(_)));
    }

    #[test]
    fn fleet_status_aggregation_and_dismiss_rules() {
        let disp = FleetDispatcher::new();
        let seed = |id: &str, states: &[FleetTargetState]| {
            let targets = states
                .iter()
                .enumerate()
                .map(|(i, st)| FleetTargetStatus {
                    host_id: format!("h-{i}"),
                    host_name: format!("Host {i}"),
                    session_id: None,
                    run_id: None,
                    state: *st,
                    message: String::new(),
                    completed_steps: None,
                    total_steps: None,
                    started_at: None,
                    ended_at: None,
                })
                .collect();
            disp.dispatches.lock().unwrap().insert(
                0,
                ActiveFleetEntry {
                    run: FleetDispatchRun {
                        dispatch_id: id.into(),
                        playbook_id: "pb".into(),
                        playbook_name: "PB".into(),
                        kind: "prompt".into(),
                        status: FleetDispatchStatus::Running,
                        started_at: Utc::now().to_rfc3339(),
                        ended_at: None,
                        display_summary: String::new(),
                        targets,
                    },
                    cancel_tx: None,
                },
            );
        };

        // Running dispatch cannot be dismissed
        seed("d-ok", &[FleetTargetState::Completed, FleetTargetState::PausedBeforeSubmit]);
        assert!(!disp.dismiss_dispatch("d-ok"));
        disp.finalize_dispatch("d-ok", false);
        assert_eq!(disp.get_dispatch("d-ok").unwrap().status, FleetDispatchStatus::Completed);
        assert!(disp.dismiss_dispatch("d-ok"));
        assert!(disp.get_dispatch("d-ok").is_none());

        // PartialFailure when mixed succeeded + failed
        seed("d-part", &[FleetTargetState::Completed, FleetTargetState::Failed]);
        disp.finalize_dispatch("d-part", false);
        assert_eq!(disp.get_dispatch("d-part").unwrap().status, FleetDispatchStatus::PartialFailure);

        // Failed when all targets failed
        seed("d-fail", &[FleetTargetState::Failed, FleetTargetState::Failed]);
        disp.finalize_dispatch("d-fail", false);
        assert_eq!(disp.get_dispatch("d-fail").unwrap().status, FleetDispatchStatus::Failed);

        // Cancelled when every target was individually stopped even if was_cancelled == false
        seed("d-ind-stop", &[FleetTargetState::Cancelled, FleetTargetState::Cancelled]);
        disp.finalize_dispatch("d-ind-stop", false);
        assert_eq!(disp.get_dispatch("d-ind-stop").unwrap().status, FleetDispatchStatus::Cancelled);
    }

    #[test]
    fn fleet_validation_enforces_vault_lock_show_sandbox_and_target_cap() {
        use crate::store::config::{SANDBOX_HOST_ID, UpsertHostInput};

        let tmp = std::env::temp_dir().join(format!(
            "versyxdesk-fleet-val-{}",
            uuid::Uuid::new_v4()
        ));
        let store = ConfigStore::new_at(tmp.clone());

        // 1. Over MAX_FLEET_TARGETS (17 distinct saved hosts) -> Invalid
        let mut ids = Vec::new();
        for i in 0..=MAX_FLEET_TARGETS {
            let h = store.upsert_host(UpsertHostInput {
                id: Some(format!("fleet-cap-{i}")),
                name: format!("Cap Host {i}"),
                description: None,
                protocol: Some(HostProtocol::Native),
                hostname: "192.0.2.10".into(),
                port: Some(4685),
                username: None,
                password: None,
                domain: None,
                security: None,
                ignore_cert: None,
                pinned_cert_sha256: None,
                mac_address: None,
                wol_broadcast: None,
                ssh_tunnel: None,
                width: None,
                height: None,
                dpi: None,
                resize_method: None,
                monitor_preset: None,
                enable_wallpaper: None,
                enable_font_smoothing: None,
                enable_desktop_composition: None,
                enable_audio: None,
                color_depth: None,
                tags: None,
                ..Default::default()
            });
            ids.push(h.id);
        }
        let cap_err = FleetDispatcher::validate_fleet_request(
            &FleetRunInput {
                playbook_id: "builtin-inspect-desktop".into(),
                host_ids: ids,
                params: HashMap::new(),
                autonomy_mode: None,
                max_steps: None,
                connect_timeout_ms: None,
                allow_cross_host: false,
            },
            &store,
        )
        .unwrap_err();
        assert!(matches!(cap_err, FleetDispatchError::Invalid(_)));

        // 2. show_sandbox == false rejects Sandbox
        store.set_show_sandbox(false);
        let sb_err = FleetDispatcher::validate_fleet_request(
            &FleetRunInput {
                playbook_id: "builtin-inspect-desktop".into(),
                host_ids: vec![SANDBOX_HOST_ID.into()],
                params: HashMap::new(),
                autonomy_mode: None,
                max_steps: None,
                connect_timeout_ms: None,
                allow_cross_host: false,
            },
            &store,
        )
        .unwrap_err();
        assert!(matches!(sb_err, FleetDispatchError::Invalid(_)));
        store.set_show_sandbox(true);

        // 3. Locked Vault fails closed with FleetDispatchError::Locked
        store
            .configure_vault_passphrase("TestPassphrase#2026", false, None, false)
            .expect("configure passphrase vault");
        store.lock_vault().expect("lock vault");
        let lock_err = FleetDispatcher::validate_fleet_request(
            &FleetRunInput {
                playbook_id: "builtin-inspect-desktop".into(),
                host_ids: vec![SANDBOX_HOST_ID.into()],
                params: HashMap::new(),
                autonomy_mode: None,
                max_steps: None,
                connect_timeout_ms: None,
                allow_cross_host: false,
            },
            &store,
        )
        .unwrap_err();
        assert!(matches!(lock_err, FleetDispatchError::Locked(_)));

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
