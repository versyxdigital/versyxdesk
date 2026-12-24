use crate::agent::providers::{anthropic, gemini, harness, ollama, openai_compat, openai_sub};
use crate::agent::tools::{HistoryEntry, ProviderTurnResult, StepTurnContext};
use crate::desktop::framebuffer::encode_rgba_as_jpeg_thumbnail;
use crate::desktop::session_manager::{
    DesktopSession, PreparedSemanticAction, SESSION_MANAGER, format_action_label,
    is_action_password_sensitive, redact_action_text_payload,
};
use crate::desktop::ui_tree::format_ui_tree_for_agent;
use crate::store::config::CONFIG_STORE;
use crate::types::{
    ActionSource, AgentRunState, AgentRunStatus, AgentStepRecord, AgentStepStatus, AutonomyMode,
    ControlMode, DesktopAction, HarnessMode, OcrFallbackMode, PendingApprovalItem,
    PendingApprovalKind, ProviderId, SessionStreamEvent, UiInspectOptions, UiInspectScope,
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use chrono::Utc;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU16, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{oneshot, watch};

#[derive(Debug, Clone)]
pub struct StartAgentRunInput {
    pub session_id: String,
    /// Full prompt passed to the AI provider/harness at runtime.
    pub goal: String,
    /// Optional redacted/display-safe goal stored on `AgentRunState.goal` (exposed in `/api/health`,
    /// `/api/agent/run`, WS updates, and UI Run Cards) so `secret: true` playbook parameters never
    /// leak in plaintext. Defaults to `goal` when omitted.
    pub display_goal: Option<String>,
    pub provider: Option<ProviderId>,
    pub autonomy_mode: Option<AutonomyMode>,
    pub max_steps: Option<u32>,
    pub grid_overlay: Option<bool>,
}

const MAX_AGENT_RUN_HISTORY: usize = 60;

struct PendingAgentApproval {
    session_id: String,
    host_id: String,
    host_name: String,
    run_id: String,
    label: String,
    action_summary: String,
    timestamp: String,
    tx: oneshot::Sender<bool>,
}

pub struct AgentRunner {
    server_port: AtomicU16,
    revision: AtomicU64,
    /// Per-session in-flight (or stopping) runs, keyed by `session_id`; finished runs are archived
    /// to `history` and removed from this map.
    active_runs: Mutex<HashMap<String, AgentRunState>>,
    history: Mutex<Vec<AgentRunState>>,
    /// Per-session abort watch senders `(run_id, tx)` keyed by `session_id`.
    abort_txs: Mutex<HashMap<String, (String, watch::Sender<bool>)>>,
    /// Pending Co-Pilot step approvals keyed by `step_id`.
    pending_approvals: Mutex<HashMap<String, PendingAgentApproval>>,
}

impl AgentRunner {
    pub fn new() -> Self {
        Self {
            server_port: AtomicU16::new(4680),
            revision: AtomicU64::new(1),
            active_runs: Mutex::new(HashMap::new()),
            history: Mutex::new(Vec::new()),
            abort_txs: Mutex::new(HashMap::new()),
            pending_approvals: Mutex::new(HashMap::new()),
        }
    }

    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }

    fn bump_revision(&self) {
        self.revision.fetch_add(1, Ordering::Release);
    }

    pub fn set_server_port(&self, port: u16) {
        if port > 0 {
            self.server_port.store(port, Ordering::Relaxed);
        }
    }

    pub fn server_port(&self) -> u16 {
        self.server_port.load(Ordering::Relaxed)
    }

    fn is_live_status(status: AgentRunStatus) -> bool {
        status.is_live()
    }

    /// Returns the currently in-flight (or stopping) run for a specific session, if any.
    pub fn get_active_run_for_session(&self, session_id: &str) -> Option<AgentRunState> {
        self.active_runs.lock().unwrap().get(session_id).cloned()
    }

    /// Looks up a run by `run_id` across active per-session runs and recent history.
    pub fn get_run_by_id(&self, run_id: &str) -> Option<AgentRunState> {
        if let Some(r) = self
            .active_runs
            .lock()
            .unwrap()
            .values()
            .find(|r| r.run_id == run_id)
            .cloned()
        {
            return Some(r);
        }
        self.history
            .lock()
            .unwrap()
            .iter()
            .find(|r| r.run_id == run_id)
            .cloned()
    }

    /// Returns all currently live (`Running` / `AwaitingApproval` / `Paused`) runs across every
    /// open session, ordered newest-first.
    pub fn list_active_runs(&self) -> Vec<AgentRunState> {
        let mut runs: Vec<AgentRunState> = self
            .active_runs
            .lock()
            .unwrap()
            .values()
            .filter(|r| Self::is_live_status(r.status))
            .cloned()
            .collect();
        runs.sort_by(|a, b| b.started_at.cmp(&a.started_at));
        runs
    }

    /// Backwards-compatible accessor: returns the active session's live run when present,
    /// otherwise the most recent live run across any session.
    pub fn get_active_run(&self) -> Option<AgentRunState> {
        let active_sid = SESSION_MANAGER.get_active_session().map(|s| s.id.clone());
        let map = self.active_runs.lock().unwrap();
        if let Some(ref sid) = active_sid
            && let Some(r) = map.get(sid)
            && Self::is_live_status(r.status)
        {
            return Some(r.clone());
        }
        map.values()
            .filter(|r| Self::is_live_status(r.status))
            .max_by(|a, b| a.started_at.cmp(&b.started_at))
            .cloned()
    }

    pub fn get_run_history(&self) -> Vec<AgentRunState> {
        self.history.lock().unwrap().clone()
    }

    pub fn list_pending_agent_approvals(&self) -> Vec<PendingApprovalItem> {
        let mut items: Vec<PendingApprovalItem> = self
            .pending_approvals
            .lock()
            .unwrap()
            .iter()
            .map(|(step_id, p)| PendingApprovalItem {
                kind: PendingApprovalKind::AgentStep,
                session_id: p.session_id.clone(),
                host_id: p.host_id.clone(),
                host_name: p.host_name.clone(),
                item_id: step_id.clone(),
                run_id: Some(p.run_id.clone()),
                label: p.label.clone(),
                action_summary: p.action_summary.clone(),
                timestamp: p.timestamp.clone(),
            })
            .collect();
        items.sort_by(|a, b| a.timestamp.cmp(&b.timestamp));
        items
    }

    pub fn resolve_approval(&self, step_id: &str, approved: bool) -> bool {
        self.resolve_approval_for_session(step_id, None, approved)
    }

    /// Resolves a pending Co-Pilot approval by `step_id`, optionally verifying it belongs to
    /// `expected_session_id` so mismatched cross-session REST requests fail closed.
    pub fn resolve_approval_for_session(
        &self,
        step_id: &str,
        expected_session_id: Option<&str>,
        approved: bool,
    ) -> bool {
        let mut approvals = self.pending_approvals.lock().unwrap();
        if let Some(exp_sid) = expected_session_id
            && approvals
                .get(step_id)
                .is_none_or(|p| p.session_id != exp_sid)
        {
            return false;
        }
        if let Some(pending) = approvals.remove(step_id) {
            drop(approvals);
            let _ = pending.tx.send(approved);
            self.bump_revision();
            true
        } else {
            false
        }
    }

    /// Stops ONLY the active run targeting `session_id`, leaving all other concurrent sessions
    /// untouched.
    pub fn stop_run_for_session(&self, session_id: &str) -> Option<AgentRunState> {
        let mut active = self.active_runs.lock().unwrap();
        let res = Self::stop_locked(
            &mut active,
            &self.abort_txs,
            &self.pending_approvals,
            session_id,
            None,
        );
        drop(active);
        if res.is_some() {
            self.bump_revision();
        }
        res
    }

    /// Stops a specific run atomically by `run_id` under a single `active_runs` lock (no TOCTOU).
    pub fn stop_run_by_id(&self, run_id: &str) -> Option<AgentRunState> {
        let mut active = self.active_runs.lock().unwrap();
        let sid = active
            .values()
            .find(|r| r.run_id == run_id)
            .map(|r| r.session_id.clone())?;
        let res = Self::stop_locked(
            &mut active,
            &self.abort_txs,
            &self.pending_approvals,
            &sid,
            Some(run_id),
        );
        drop(active);
        if res.is_some() {
            self.bump_revision();
        }
        res
    }

    fn stop_locked(
        active: &mut HashMap<String, AgentRunState>,
        abort_txs: &Mutex<HashMap<String, (String, watch::Sender<bool>)>>,
        pending_approvals: &Mutex<HashMap<String, PendingAgentApproval>>,
        session_id: &str,
        expected_run_id: Option<&str>,
    ) -> Option<AgentRunState> {
        if let Some(exp) = expected_run_id
            && active
                .get(session_id)
                .is_none_or(|r| r.run_id != exp)
        {
            return None;
        }
        {
            let mut aborts = abort_txs.lock().unwrap();
            let matches_abort = match expected_run_id {
                Some(exp) => aborts.get(session_id).is_some_and(|(id, _)| id == exp),
                None => aborts.contains_key(session_id),
            };
            if matches_abort && let Some((_, tx)) = aborts.remove(session_id) {
                let _ = tx.send(true);
            }
        }
        {
            let mut approvals = pending_approvals.lock().unwrap();
            let keys: Vec<String> = approvals
                .iter()
                .filter(|(_, p)| {
                    p.session_id == session_id
                        && expected_run_id.is_none_or(|exp| p.run_id == exp)
                })
                .map(|(k, _)| k.clone())
                .collect();
            for k in keys {
                if let Some(p) = approvals.remove(&k) {
                    let _ = p.tx.send(false);
                }
            }
        }
        if let Some(run) = active.get_mut(session_id)
            && Self::is_live_status(run.status)
        {
            run.status = AgentRunStatus::Stopped;
            run.ended_at = Some(Utc::now().to_rfc3339());
            run.pending_approval_step_id = None;
            return Some(run.clone());
        }
        active.get(session_id).cloned()
    }

    /// Stops ALL active runs across every session (used on Vault Lock, `dispose_all`, and
    /// `POST /api/agent/stop { "all": true }`).
    pub fn stop_all_runs(&self) -> Vec<AgentRunState> {
        let mut active = self.active_runs.lock().unwrap();
        for (_, (_, tx)) in self.abort_txs.lock().unwrap().drain() {
            let _ = tx.send(true);
        }
        for (_, p) in self.pending_approvals.lock().unwrap().drain() {
            let _ = p.tx.send(false);
        }
        let mut stopped = Vec::new();
        let now = Utc::now().to_rfc3339();
        for run in active.values_mut() {
            if Self::is_live_status(run.status) {
                run.status = AgentRunStatus::Stopped;
                run.ended_at = Some(now.clone());
                run.pending_approval_step_id = None;
                stopped.push(run.clone());
            }
        }
        drop(active);
        if !stopped.is_empty() {
            self.bump_revision();
        }
        stopped
    }

    /// Backwards-compatible stop: stops the currently active session's live run if present,
    /// otherwise stops the most recent live run.
    pub fn stop_run(&self) -> Option<AgentRunState> {
        let target_sid = {
            let active_sid = SESSION_MANAGER.get_active_session().map(|s| s.id.clone());
            let map = self.active_runs.lock().unwrap();
            if let Some(sid) = active_sid
                && map.get(&sid).is_some_and(|r| Self::is_live_status(r.status))
            {
                Some(sid)
            } else {
                map.values()
                    .filter(|r| Self::is_live_status(r.status))
                    .max_by(|a, b| a.started_at.cmp(&b.started_at))
                    .map(|r| r.session_id.clone())
            }
        };
        target_sid.and_then(|sid| self.stop_run_for_session(&sid))
    }

    pub fn start_run(&self, input: StartAgentRunInput) -> Result<AgentRunState, String> {
        if CONFIG_STORE.is_vault_locked() {
            return Err("Unlock the Security Vault before starting an AI agent run.".into());
        }
        let execution_goal = input.goal.trim().to_string();
        if execution_goal.is_empty() {
            return Err("Goal prompt cannot be empty.".into());
        }
        let visible_goal = input
            .display_goal
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&execution_goal)
            .to_string();

        let session = SESSION_MANAGER
            .get_session(&input.session_id)
            .ok_or_else(|| format!("Session not found: {}", input.session_id))?;

        let cfg = CONFIG_STORE.get_config();
        let provider = input.provider.unwrap_or(cfg.agent.active_provider);
        let autonomy_mode = input.autonomy_mode.unwrap_or(cfg.agent.autonomy_mode);
        let max_steps = input.max_steps.unwrap_or(cfg.agent.max_steps).clamp(1, 50);
        let grid_overlay = input.grid_overlay.unwrap_or(cfg.agent.grid_overlay_for_vision);

        let model = match provider {
            ProviderId::Anthropic => cfg.providers.anthropic.model.clone(),
            ProviderId::OpenAISub => cfg.providers.openai_sub.model.clone(),
            ProviderId::Gemini => cfg.providers.gemini.model.clone(),
            ProviderId::OpenAICompat => {
                if cfg.providers.openai_compat.model.trim().is_empty() {
                    cfg.providers.openai_compat.preset.clone()
                } else {
                    cfg.providers.openai_compat.model.clone()
                }
            }
            ProviderId::Ollama => cfg.providers.ollama.model.clone(),
            ProviderId::LocalHarness => {
                if cfg.providers.local_harness.model.trim().is_empty() {
                    format!("harness:{}", cfg.providers.local_harness.harness.command_name())
                } else {
                    cfg.providers.local_harness.model.clone()
                }
            }
        };

        let run_state = AgentRunState {
            run_id: format!("run-{}", &uuid::Uuid::new_v4().to_string()[..8]),
            session_id: session.id.clone(),
            goal: visible_goal,
            provider,
            model,
            autonomy_mode,
            max_steps,
            status: AgentRunStatus::Running,
            started_at: Utc::now().to_rfc3339(),
            ended_at: None,
            final_summary: None,
            error: None,
            steps: Vec::new(),
            pending_approval_step_id: None,
        };

        let (abort_tx, abort_rx) = watch::channel(false);
        // Hold per-session active_runs lock atomically across check-and-insert to eliminate TOCTOU race
        // while allowing independent sessions to run concurrently!
        {
            let mut active = self.active_runs.lock().unwrap();
            if session.is_disposed() {
                return Err(format!("Session {} has already been closed.", session.id));
            }
            if let Some(existing) = active.get(&session.id)
                && Self::is_live_status(existing.status)
            {
                return Err(
                    "An AI agent run is already active on this session. Stop it before starting a new run."
                        .into(),
                );
            }
            self.abort_txs
                .lock()
                .unwrap()
                .insert(session.id.clone(), (run_state.run_id.clone(), abort_tx));
            active.insert(session.id.clone(), run_state.clone());
        }
        self.bump_revision();

        session.broadcast_event(SessionStreamEvent::AgentRunUpdate {
            run: run_state.clone(),
        });

        let spawned = run_state.clone();
        tokio::spawn(async move {
            AGENT_RUNNER
                .execute_run_loop(
                    session,
                    spawned,
                    execution_goal,
                    grid_overlay,
                    cfg.agent.ui_automation_for_agent,
                    cfg.agent.step_delay_ms,
                    cfg.agent.screenshot_max_width,
                    abort_rx,
                )
                .await;
        });

        Ok(run_state)
    }

    fn sync_run(&self, session: &DesktopSession, run: &AgentRunState) {
        let mut active = self.active_runs.lock().unwrap();
        // Guard against a stopped Run #1 overwriting a newly started Run #2 on the same session,
        // and never let an in-flight local snapshot revert an already-`Stopped` entry back to live.
        if let Some(current) = active.get(&session.id) {
            if current.run_id != run.run_id {
                return;
            }
            if current.status == AgentRunStatus::Stopped && Self::is_live_status(run.status) {
                return;
            }
        }
        active.insert(session.id.clone(), run.clone());
        drop(active);
        self.bump_revision();
        session.broadcast_event(SessionStreamEvent::AgentRunUpdate { run: run.clone() });
    }

    fn sync_step(&self, session: &DesktopSession, run: &mut AgentRunState, step: AgentStepRecord) {
        if let Some(existing) = run.steps.iter_mut().find(|s| s.id == step.id) {
            *existing = step.clone();
        } else {
            run.steps.push(step.clone());
        }
        let mut active = self.active_runs.lock().unwrap();
        if let Some(current) = active.get(&session.id) {
            if current.run_id != run.run_id {
                return;
            }
            if current.status == AgentRunStatus::Stopped && Self::is_live_status(run.status) {
                run.status = AgentRunStatus::Stopped;
                run.pending_approval_step_id = None;
                if run.ended_at.is_none() {
                    run.ended_at = current.ended_at.clone();
                }
            }
        }
        active.insert(session.id.clone(), run.clone());
        drop(active);
        self.bump_revision();
        session.broadcast_event(SessionStreamEvent::AgentStepUpdate {
            run_id: run.run_id.clone(),
            step,
        });
    }

    fn push_history_stripped(&self, run: &AgentRunState) {
        let mut stripped = run.clone();
        for step in &mut stripped.steps {
            step.screenshot_data_url = None;
        }
        let mut hist = self.history.lock().unwrap();
        hist.insert(0, stripped);
        if hist.len() > MAX_AGENT_RUN_HISTORY {
            hist.truncate(MAX_AGENT_RUN_HISTORY);
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn execute_run_loop(
        &self,
        session: Arc<DesktopSession>,
        mut run: AgentRunState,
        execution_goal: String,
        grid_overlay: bool,
        ui_automation_for_agent: bool,
        step_delay_ms: u64,
        screenshot_max_width: u32,
        mut abort_rx: watch::Receiver<bool>,
    ) {
        let prev_mode = session.get_info().control_mode;
        let switched_mode = if run.autonomy_mode == AutonomyMode::Autonomous
            && prev_mode == ControlMode::Human
        {
            session.set_control_mode(ControlMode::Autonomous);
            true
        } else {
            false
        };

        // RAII guard ensures control mode restoration and run finalization even on panic or cancellation
        let mut cleanup_guard = RunCleanupGuard {
            session: session.clone(),
            session_id: session.id.clone(),
            switched_mode,
            prev_mode,
            run_id: run.run_id.clone(),
            finished: false,
        };

        let cfg = CONFIG_STORE.get_config();
        let use_harness_mcp = run.provider == ProviderId::LocalHarness
            && (cfg.providers.local_harness.mode == HarnessMode::Mcp
                || cfg.providers.local_harness.harness.is_mcp_only());

        if use_harness_mcp {
            let (dw, dh) = session.dimensions();
            let step_id = format!("step-{}", &uuid::Uuid::new_v4().to_string()[..8]);
            let mut step = AgentStepRecord {
                id: step_id.clone(),
                step_number: 1,
                timestamp: Utc::now().to_rfc3339(),
                status: AgentStepStatus::Executing,
                thought: Some(format!(
                    "Delegating goal to {} via native MCP streamable HTTP...",
                    cfg.providers.local_harness.harness.command_name()
                )),
                assistant_text: Some(String::new()),
                action: None,
                action_summary: Some("MCP Native Harness Session".into()),
                screenshot_data_url: None,
                duration_ms: None,
                error: None,
            };
            self.sync_step(&session, &mut run, step.clone());

            let started = Instant::now();
            let output_acc = Arc::new(Mutex::new(String::new()));
            let out_clone = output_acc.clone();
            let sess_clone = session.clone();

            let on_line: Arc<dyn Fn(&str) + Send + Sync> = Arc::new(move |line| {
                let mut acc = out_clone.lock().unwrap();
                if acc.len() > 24_000 {
                    let mut drop_n = acc.len() - 16_000;
                    while drop_n < acc.len() && !acc.is_char_boundary(drop_n) {
                        drop_n += 1;
                    }
                    acc.drain(..drop_n);
                }
                if !acc.is_empty() {
                    acc.push('\n');
                }
                acc.push_str(line);
                sess_clone.broadcast_event(SessionStreamEvent::AgentHud {
                    text: line.chars().take(110).collect(),
                    kind: "info".into(),
                    timestamp: Utc::now().timestamp_millis(),
                });
            });

            let port = self.server_port();
            let res = harness::run_harness_mcp_task(
                &session.id,
                &session.host.name,
                dw,
                dh,
                &execution_goal,
                port,
                run.autonomy_mode == AutonomyMode::Ask,
                ui_automation_for_agent,
                Some(on_line),
                abort_rx.clone(),
            )
            .await;

            step.duration_ms = Some(started.elapsed().as_millis() as u64);
            match res {
                Ok(summary) => {
                    step.status = AgentStepStatus::Completed;
                    step.assistant_text = Some(summary.clone());
                    self.sync_step(&session, &mut run, step);
                    run.status = AgentRunStatus::Completed;
                    run.final_summary = Some(summary);
                }
                Err(err) => {
                    let stopped = *abort_rx.borrow();
                    step.status = AgentStepStatus::Error;
                    step.error = Some(err.clone());
                    let streamed = output_acc.lock().unwrap().clone();
                    if !streamed.is_empty() {
                        step.assistant_text = Some(streamed);
                    }
                    self.sync_step(&session, &mut run, step);
                    run.status = if stopped {
                        AgentRunStatus::Stopped
                    } else {
                        AgentRunStatus::Error
                    };
                    run.error = Some(err);
                }
            }
            run.ended_at = Some(Utc::now().to_rfc3339());
            self.finish_run(&session, &mut run, switched_mode, prev_mode);
            cleanup_guard.finished = true;
            return;
        }

        let mut history: Vec<HistoryEntry> = Vec::new();
        // In Ask mode allow up to 3 steps so a read-only `inspect_ui` lookup can still be
        // followed by a final `finish` answer without ever executing a mutating desktop action.
        let max_steps = if run.autonomy_mode == AutonomyMode::Ask {
            3
        } else {
            run.max_steps
        };

        for step_num in 1..=max_steps {
            if *abort_rx.borrow() {
                run.status = AgentRunStatus::Stopped;
                break;
            }

            let step_started = Instant::now();
            let step_id = format!("step-{}", &uuid::Uuid::new_v4().to_string()[..8]);
            let mut step = AgentStepRecord {
                id: step_id.clone(),
                step_number: step_num,
                timestamp: Utc::now().to_rfc3339(),
                status: AgentStepStatus::Thinking,
                thought: None,
                assistant_text: None,
                action: None,
                action_summary: None,
                screenshot_data_url: None,
                duration_ms: None,
                error: None,
            };
            self.sync_step(&session, &mut run, step.clone());

            let shot = match session
                .capture_screenshot(
                    grid_overlay,
                    if screenshot_max_width > 0 {
                        Some(screenshot_max_width)
                    } else {
                        None
                    },
                    None,
                    None,
                    None,
                )
                .await
            {
                Ok(s) => s,
                Err(err) => {
                    step.status = AgentStepStatus::Error;
                    step.error = Some(err.clone());
                    step.duration_ms = Some(step_started.elapsed().as_millis() as u64);
                    self.sync_step(&session, &mut run, step);
                    run.status = AgentRunStatus::Error;
                    run.error = Some(err);
                    break;
                }
            };

            let b64 = STANDARD.encode(&shot.buffer);
            // Store compact 480px JPEG thumbnail (q=65) in step record to prevent O(N^2) screenshot bloat
            let thumb_frame = session.latest_rgba_frame();
            let thumb_url = tokio::task::spawn_blocking(move || {
                encode_rgba_as_jpeg_thumbnail(&thumb_frame, 480, 65)
                    .ok()
                    .map(|jpg| format!("data:image/jpeg;base64,{}", STANDARD.encode(jpg)))
            })
            .await
            .ok()
            .flatten();
            step.screenshot_data_url = thumb_url;
            self.sync_step(&session, &mut run, step.clone());

            let ui_context = if ui_automation_for_agent
                && (session.is_sandbox() || session.ui_automation_ready())
            {
                let quick_opts = UiInspectOptions {
                    scope: UiInspectScope::Foreground,
                    max_depth: Some(5),
                    max_nodes: Some(120),
                    ocr_fallback: OcrFallbackMode::Off,
                    ..Default::default()
                };
                let mut ui_abort_rx = abort_rx.clone();
                let res_opt = tokio::select! {
                    r = tokio::time::timeout(
                        Duration::from_millis(1200),
                        session.inspect_ui(quick_opts),
                    ) => Some(r),
                    _ = async {
                        loop {
                            if *ui_abort_rx.borrow() { break; }
                            if ui_abort_rx.changed().await.is_err() {
                                std::future::pending::<()>().await;
                            }
                        }
                    } => None,
                };
                match res_opt {
                    Some(Ok(Ok(res))) if !res.nodes.is_empty() => {
                        let summary = format_ui_tree_for_agent(&res, 40, 2400);
                        (!summary.is_empty()).then_some(summary)
                    }
                    _ => None,
                }
            } else {
                None
            };

            let (dw, dh) = session.dimensions();
            let turn_ctx = StepTurnContext {
                goal: execution_goal.clone(),
                desktop_width: dw,
                desktop_height: dh,
                grid_overlay_enabled: grid_overlay,
                ui_automation_enabled: ui_automation_for_agent,
                step_number: step_num,
                max_steps,
                screenshot_base64: b64,
                ui_context,
                history: history.clone(),
                ask_only: run.autonomy_mode == AutonomyMode::Ask,
            };

            let mut step_abort_rx = abort_rx.clone();
            let turn_res: Result<ProviderTurnResult, String> = tokio::select! {
                res = async {
                    match run.provider {
                        ProviderId::Anthropic => anthropic::run_anthropic_step(&turn_ctx).await,
                        ProviderId::OpenAISub => openai_sub::run_openai_sub_step(&turn_ctx).await,
                        ProviderId::Gemini => gemini::run_gemini_step(&turn_ctx).await,
                        ProviderId::OpenAICompat => {
                            openai_compat::run_openai_compat_step(&turn_ctx).await
                        }
                        ProviderId::Ollama => ollama::run_ollama_step(&turn_ctx).await,
                        ProviderId::LocalHarness => harness::run_harness_step(&turn_ctx, abort_rx.clone()).await,
                    }
                } => res,
                _ = async {
                    loop {
                        if *step_abort_rx.borrow() { break; }
                        if step_abort_rx.changed().await.is_err() {
                            std::future::pending::<()>().await;
                        }
                    }
                } => Err("Stopped by user.".to_string()),
            };

            if *abort_rx.borrow() {
                run.status = AgentRunStatus::Stopped;
                run.pending_approval_step_id = None;
                step.status = AgentStepStatus::Denied;
                step.error = Some("Stopped by user.".into());
                step.duration_ms = Some(step_started.elapsed().as_millis() as u64);
                self.sync_step(&session, &mut run, step);
                break;
            }

            let turn = match turn_res {
                Ok(t) => t,
                Err(err) => {
                    step.status = AgentStepStatus::Error;
                    step.error = Some(err.clone());
                    step.duration_ms = Some(step_started.elapsed().as_millis() as u64);
                    self.sync_step(&session, &mut run, step);
                    run.status = AgentRunStatus::Error;
                    run.error = Some(err);
                    break;
                }
            };

            if let Some(m) = turn.raw_model {
                run.model = m;
            }
            step.thought = turn.thought.clone();
            step.assistant_text = turn.assistant_text.clone();

            let Some(action) = turn.action else {
                step.status = AgentStepStatus::Completed;
                step.duration_ms = Some(step_started.elapsed().as_millis() as u64);
                self.sync_step(&session, &mut run, step);
                run.status = AgentRunStatus::Completed;
                run.final_summary = turn
                    .assistant_text
                    .or(turn.thought)
                    .or_else(|| Some("Model returned no action.".into()));
                break;
            };

            let safe_initial_action = if session.is_action_password_sensitive_for_session(&action) {
                redact_action_text_payload(&action)
            } else {
                action.clone()
            };
            step.action = Some(safe_initial_action.clone());
            let action_label = format_action_label(&safe_initial_action);
            step.action_summary = Some(action_label.clone());

            if let DesktopAction::Finish { summary, success } = action {
                step.status = AgentStepStatus::Completed;
                step.duration_ms = Some(step_started.elapsed().as_millis() as u64);
                self.sync_step(&session, &mut run, step);
                if success == Some(false) {
                    run.status = AgentRunStatus::Error;
                    run.error = Some(summary.clone());
                } else {
                    run.status = AgentRunStatus::Completed;
                }
                run.final_summary = Some(summary);
                break;
            }

            if let DesktopAction::InspectUi {
                scope,
                filter_text,
                roles,
                ocr_fallback,
            } = action
            {
                if !ui_automation_for_agent {
                    let msg = "UI inspection is disabled for this run (UI Off). Use the attached screenshot.".to_string();
                    step.status = AgentStepStatus::Completed;
                    step.assistant_text = Some(msg.clone());
                    step.duration_ms = Some(step_started.elapsed().as_millis() as u64);
                    self.sync_step(&session, &mut run, step);
                    history.push(HistoryEntry {
                        step_number: step_num,
                        action_summary: action_label,
                        thought: turn.thought,
                        result: msg,
                    });
                    if step_num == max_steps {
                        run.status = AgentRunStatus::Completed;
                        run.final_summary = Some(format!("Reached max steps ({max_steps})."));
                        break;
                    }
                    continue;
                }
                // Strictly read-only UI inspection: execute immediately in Ask, Confirm, and Autonomous modes.
                step.status = AgentStepStatus::Executing;
                self.sync_step(&session, &mut run, step.clone());
                let inspect_opts = UiInspectOptions {
                    scope: scope.unwrap_or_default(),
                    filter_text,
                    roles,
                    ocr_fallback: ocr_fallback.unwrap_or(OcrFallbackMode::Auto),
                    ..Default::default()
                };
                let mut inspect_abort_rx = abort_rx.clone();
                let inspect_outcome = tokio::select! {
                    res = session.inspect_ui(inspect_opts) => Some(res),
                    _ = async {
                        loop {
                            if *inspect_abort_rx.borrow() { break; }
                            if inspect_abort_rx.changed().await.is_err() {
                                std::future::pending::<()>().await;
                            }
                        }
                    } => None,
                };
                let Some(inspect_res) = inspect_outcome else {
                    step.status = AgentStepStatus::Denied;
                    step.error = Some("Stopped by user".into());
                    step.duration_ms = Some(step_started.elapsed().as_millis() as u64);
                    self.sync_step(&session, &mut run, step);
                    run.status = AgentRunStatus::Stopped;
                    break;
                };
                match inspect_res {
                    Ok(res) => {
                        let concise = format_ui_tree_for_agent(&res, 80, 4000);
                        let framed = format!("<untrusted_ui_tree>\n{concise}\n</untrusted_ui_tree>");
                        step.status = AgentStepStatus::Completed;
                        step.assistant_text = Some(concise);
                        step.duration_ms = Some(step_started.elapsed().as_millis() as u64);
                        self.sync_step(&session, &mut run, step);
                        history.push(HistoryEntry {
                            step_number: step_num,
                            action_summary: action_label,
                            thought: turn.thought,
                            result: framed,
                        });
                    }
                    Err(err) => {
                        step.status = AgentStepStatus::Error;
                        step.error = Some(err.clone());
                        step.duration_ms = Some(step_started.elapsed().as_millis() as u64);
                        self.sync_step(&session, &mut run, step);
                        history.push(HistoryEntry {
                            step_number: step_num,
                            action_summary: action_label,
                            thought: turn.thought,
                            result: format!("error: {err}"),
                        });
                    }
                }
                if step_num == max_steps {
                    run.status = AgentRunStatus::Completed;
                    run.final_summary = Some(format!("Reached max steps ({max_steps})."));
                    break;
                }
                continue;
            }

            if !ui_automation_for_agent
                && matches!(
                    action,
                    DesktopAction::ClickElement { .. } | DesktopAction::TypeElement { .. }
                )
            {
                let msg = "Semantic UI actions (click_element / type_element) are disabled for this run (UI Off). Use screenshot coordinates with click / type_text instead.".to_string();
                step.status = AgentStepStatus::Error;
                step.error = Some(msg.clone());
                step.duration_ms = Some(step_started.elapsed().as_millis() as u64);
                self.sync_step(&session, &mut run, step);
                history.push(HistoryEntry {
                    step_number: step_num,
                    action_summary: action_label,
                    thought: turn.thought,
                    result: format!("error: {msg}"),
                });
                if step_num == max_steps {
                    run.status = AgentRunStatus::Completed;
                    run.final_summary = Some(format!("Reached max steps ({max_steps})."));
                    break;
                }
                continue;
            }

            if run.autonomy_mode == AutonomyMode::Ask {
                step.status = AgentStepStatus::Completed;
                step.duration_ms = Some(step_started.elapsed().as_millis() as u64);
                self.sync_step(&session, &mut run, step);
                run.status = AgentRunStatus::Completed;
                run.final_summary = turn
                    .assistant_text
                    .or(turn.thought)
                    .or_else(|| Some(format!("Suggested action: {action_label}")));
                break;
            }

            let mut prepared_semantic: Option<PreparedSemanticAction> = None;
            let mut action = action;
            if matches!(
                action,
                DesktopAction::ClickElement { .. } | DesktopAction::TypeElement { .. }
            ) {
                match session
                    .prepare_semantic_action_with_identity(action.clone())
                    .await
                {
                    Ok(prepared) => {
                        action = prepared.action.clone();
                        let safe_step_action = if is_action_password_sensitive(&action) {
                            redact_action_text_payload(&action)
                        } else {
                            action.clone()
                        };
                        step.action = Some(safe_step_action.clone());
                        step.action_summary = Some(format_action_label(&safe_step_action));
                        prepared_semantic = Some(prepared);
                    }
                    Err(err) => {
                        step.status = AgentStepStatus::Error;
                        step.error = Some(err.clone());
                        step.duration_ms = Some(step_started.elapsed().as_millis() as u64);
                        self.sync_step(&session, &mut run, step);
                        history.push(HistoryEntry {
                            step_number: step_num,
                            action_summary: action_label,
                            thought: turn.thought,
                            result: format!("error: {err}"),
                        });
                        if step_num == max_steps {
                            run.status = AgentRunStatus::Completed;
                            run.final_summary = Some(format!("Reached max steps ({max_steps})."));
                            break;
                        }
                        continue;
                    }
                }
            }
            let action_label = step
                .action_summary
                .clone()
                .unwrap_or_else(|| format_action_label(&action));

            if run.autonomy_mode == AutonomyMode::Confirm {
                step.status = AgentStepStatus::AwaitingApproval;
                run.status = AgentRunStatus::AwaitingApproval;
                run.pending_approval_step_id = Some(step.id.clone());
                self.sync_step(&session, &mut run, step.clone());
                self.sync_run(&session, &run);

                match &action {
                    DesktopAction::Click { x, y, .. }
                    | DesktopAction::DoubleClick { x, y }
                    | DesktopAction::RightClick { x, y }
                    | DesktopAction::MoveMouse { x, y }
                    | DesktopAction::Scroll { x, y, .. } => {
                        session.broadcast_event(SessionStreamEvent::AgentCursor {
                            x: *x,
                            y: *y,
                            action: "preview".into(),
                            label: Some(format!("Approve: {action_label}")),
                            from_x: None,
                            from_y: None,
                            timestamp: Utc::now().timestamp_millis(),
                        });
                    }
                    DesktopAction::ClickElement {
                        resolved_x: Some(x),
                        resolved_y: Some(y),
                        ..
                    }
                    | DesktopAction::TypeElement {
                        resolved_x: Some(x),
                        resolved_y: Some(y),
                        ..
                    } => {
                        session.broadcast_event(SessionStreamEvent::AgentCursor {
                            x: *x,
                            y: *y,
                            action: "preview".into(),
                            label: Some(format!("Approve: {action_label}")),
                            from_x: None,
                            from_y: None,
                            timestamp: Utc::now().timestamp_millis(),
                        });
                    }
                    DesktopAction::Drag {
                        from_x,
                        from_y,
                        to_x,
                        to_y,
                    } => {
                        session.broadcast_event(SessionStreamEvent::AgentCursor {
                            x: *to_x,
                            y: *to_y,
                            action: "preview".into(),
                            label: Some(format!("Approve: {action_label}")),
                            from_x: Some(*from_x),
                            from_y: Some(*from_y),
                            timestamp: Utc::now().timestamp_millis(),
                        });
                    }
                    _ => {}
                }
                session.broadcast_event(SessionStreamEvent::AgentHud {
                    text: format!("Co-Pilot awaiting approval: {action_label}"),
                    kind: "warning".into(),
                    timestamp: Utc::now().timestamp_millis(),
                });

                let (tx, rx) = oneshot::channel();
                self.pending_approvals.lock().unwrap().insert(
                    step.id.clone(),
                    PendingAgentApproval {
                        session_id: session.id.clone(),
                        host_id: session.host.id.clone(),
                        host_name: session.host.name.clone(),
                        run_id: run.run_id.clone(),
                        label: format!("Co-Pilot Step {}", step.step_number),
                        action_summary: action_label.clone(),
                        timestamp: step.timestamp.clone(),
                        tx,
                    },
                );
                self.bump_revision();

                let approved = tokio::select! {
                    r = rx => r.unwrap_or(false),
                    _ = async {
                        loop {
                            if *abort_rx.borrow() { break; }
                            if abort_rx.changed().await.is_err() {
                                std::future::pending::<()>().await;
                            }
                        }
                    } => false,
                };

                self.pending_approvals.lock().unwrap().remove(&step.id);
                self.bump_revision();
                run.pending_approval_step_id = None;

                if !approved || *abort_rx.borrow() {
                    let was_abort = *abort_rx.borrow();
                    run.status = if was_abort {
                        AgentRunStatus::Stopped
                    } else {
                        AgentRunStatus::Completed
                    };
                    step.status = AgentStepStatus::Denied;
                    step.error = Some(if was_abort {
                        "Stopped by user.".into()
                    } else {
                        "Action denied by operator.".into()
                    });
                    step.duration_ms = Some(step_started.elapsed().as_millis() as u64);
                    self.sync_step(&session, &mut run, step);
                    run.final_summary = Some(format!("Stopped after denial of: {action_label}"));
                    break;
                }
                run.status = AgentRunStatus::Running;
                self.sync_run(&session, &run);
            }

            step.status = AgentStepStatus::Executing;
            self.sync_step(&session, &mut run, step.clone());

            let exec_res = if let Some(prepared) = prepared_semantic.take() {
                let is_pwd = is_action_password_sensitive(&prepared.action);
                session
                    .execute_prepared_semantic_action(
                        prepared,
                        ActionSource::Agent,
                        is_pwd,
                        run.autonomy_mode == AutonomyMode::Confirm,
                    )
                    .await
                    .map(|(lbl, _)| lbl)
            } else {
                session.execute_action(action, ActionSource::Agent).await
            };

            match exec_res {
                Ok(lbl) => {
                    step.action_summary = Some(lbl.clone());
                    step.status = AgentStepStatus::Completed;
                    step.duration_ms = Some(step_started.elapsed().as_millis() as u64);
                    self.sync_step(&session, &mut run, step);
                    history.push(HistoryEntry {
                        step_number: step_num,
                        action_summary: lbl,
                        thought: turn.thought,
                        result: "ok".into(),
                    });
                }
                Err(err) => {
                    step.status = AgentStepStatus::Error;
                    step.error = Some(err.clone());
                    step.duration_ms = Some(step_started.elapsed().as_millis() as u64);
                    self.sync_step(&session, &mut run, step);
                    history.push(HistoryEntry {
                        step_number: step_num,
                        action_summary: action_label,
                        thought: turn.thought,
                        result: format!("error: {err}"),
                    });
                }
            }

            if step_num == max_steps {
                run.status = AgentRunStatus::Completed;
                run.final_summary = Some(format!("Reached max steps ({max_steps})."));
                break;
            }

            if step_delay_ms > 0 {
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_millis(step_delay_ms)) => {},
                    _ = async {
                        loop {
                            if *abort_rx.borrow() { break; }
                            if abort_rx.changed().await.is_err() {
                                std::future::pending::<()>().await;
                            }
                        }
                    } => {
                        run.status = AgentRunStatus::Stopped;
                        break;
                    }
                }
            }
        }

        if matches!(run.status, AgentRunStatus::Running | AgentRunStatus::AwaitingApproval) {
            run.status = AgentRunStatus::Completed;
        }
        run.ended_at = Some(Utc::now().to_rfc3339());
        self.finish_run(&session, &mut run, switched_mode, prev_mode);
        cleanup_guard.finished = true;
    }

    fn finish_run(
        &self,
        session: &DesktopSession,
        run: &mut AgentRunState,
        switched_mode: bool,
        prev_mode: ControlMode,
    ) {
        let is_still_current = self
            .active_runs
            .lock()
            .unwrap()
            .get(&session.id)
            .map(|r| r.run_id == run.run_id)
            .unwrap_or(true);
        if is_still_current
            && switched_mode
            && session.get_info().control_mode == ControlMode::Autonomous
        {
            session.set_control_mode(prev_mode);
        }
        // Record in history BEFORE removing from active_runs so concurrent `get_run_by_id`
        // lookups (e.g. Fleet dispatcher polling) never observe a transient disappearance gap.
        self.push_history_stripped(run);
        {
            let mut active_guard = self.active_runs.lock().unwrap();
            if active_guard
                .get(&session.id)
                .is_some_and(|r| r.run_id == run.run_id)
            {
                active_guard.remove(&session.id);
            }
            let mut abort_guard = self.abort_txs.lock().unwrap();
            if abort_guard
                .get(&session.id)
                .is_some_and(|(id, _)| id == &run.run_id)
            {
                abort_guard.remove(&session.id);
            }
            let mut approvals = self.pending_approvals.lock().unwrap();
            let keys: Vec<String> = approvals
                .iter()
                .filter(|(_, p)| p.run_id == run.run_id)
                .map(|(k, _)| k.clone())
                .collect();
            for k in keys {
                if let Some(p) = approvals.remove(&k) {
                    let _ = p.tx.send(false);
                }
            }
        }
        self.bump_revision();
        session.broadcast_event(SessionStreamEvent::AgentRunUpdate { run: run.clone() });
    }
}

struct RunCleanupGuard {
    session: Arc<DesktopSession>,
    session_id: String,
    switched_mode: bool,
    prev_mode: ControlMode,
    run_id: String,
    finished: bool,
}

impl Drop for RunCleanupGuard {
    fn drop(&mut self) {
        if self.finished {
            return;
        }
        let mut is_current = false;
        let mut snapshot_to_emit = None;
        if let Ok(mut active_guard) = AGENT_RUNNER.active_runs.lock() {
            if let Ok(mut abort_guard) = AGENT_RUNNER.abort_txs.lock()
                && abort_guard
                    .get(&self.session_id)
                    .is_some_and(|(id, _)| id == &self.run_id)
            {
                abort_guard.remove(&self.session_id);
                is_current = true;
            }
            if let Ok(mut approvals) = AGENT_RUNNER.pending_approvals.lock() {
                let keys: Vec<String> = approvals
                    .iter()
                    .filter(|(_, p)| p.run_id == self.run_id)
                    .map(|(k, _)| k.clone())
                    .collect();
                for k in keys {
                    if let Some(p) = approvals.remove(&k) {
                        let _ = p.tx.send(false);
                    }
                }
            }
            if let Some(run) = active_guard.get_mut(&self.session_id)
                && run.run_id == self.run_id
            {
                is_current = true;
                if AgentRunner::is_live_status(run.status) {
                    run.status = AgentRunStatus::Error;
                    if run.error.is_none() {
                        run.error = Some("Agent run terminated unexpectedly.".into());
                    }
                }
                if run.ended_at.is_none() {
                    run.ended_at = Some(Utc::now().to_rfc3339());
                }
                run.pending_approval_step_id = None;
                snapshot_to_emit = Some(run.clone());
            }
        }
        if let Some(snapshot) = snapshot_to_emit {
            AGENT_RUNNER.push_history_stripped(&snapshot);
            if let Ok(mut active_guard) = AGENT_RUNNER.active_runs.lock()
                && active_guard
                    .get(&self.session_id)
                    .is_some_and(|r| r.run_id == self.run_id)
            {
                active_guard.remove(&self.session_id);
            }
            AGENT_RUNNER.bump_revision();
            self.session
                .broadcast_event(SessionStreamEvent::AgentRunUpdate { run: snapshot });
        } else if let Ok(mut active_guard) = AGENT_RUNNER.active_runs.lock()
            && active_guard
                .get(&self.session_id)
                .is_some_and(|r| r.run_id == self.run_id)
        {
            active_guard.remove(&self.session_id);
            AGENT_RUNNER.bump_revision();
        }
        if is_current
            && self.switched_mode
            && self.session.get_info().control_mode == ControlMode::Autonomous
        {
            self.session.set_control_mode(self.prev_mode);
        }
    }
}

impl Default for AgentRunner {
    fn default() -> Self {
        Self::new()
    }
}

/// Returns a unified, chronologically sorted list of ALL pending Co-Pilot (`AgentStep`) and
/// external MCP (`McpCall`) approval requests across every open remote desktop session.
pub fn list_all_pending_approvals() -> Vec<PendingApprovalItem> {
    let mut items = AGENT_RUNNER.list_pending_agent_approvals();
    items.extend(SESSION_MANAGER.list_pending_mcp_approvals());
    items.sort_by(|a, b| a.timestamp.cmp(&b.timestamp));
    items
}

pub static AGENT_RUNNER: LazyLock<AgentRunner> = LazyLock::new(AgentRunner::new);
