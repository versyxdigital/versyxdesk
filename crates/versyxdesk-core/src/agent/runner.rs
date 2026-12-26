use crate::agent::providers::{anthropic, gemini, harness, ollama, openai_compat, openai_sub};
use crate::agent::threads::{THREAD_STORE, is_valid_thread_id};
use crate::agent::tools::{HistoryEntry, ProviderTurnResult, StepTurnContext};
use crate::desktop::coop::{
    FreshnessVerdict, LeaseAcquireRequest, LeaseCursorTag, MAX_AGENTS_PER_SESSION_HARD_CAP,
    MAX_STALE_RETRIES_PER_STEP, MAX_TOTAL_ACTIVE_AGENT_RUNS, ObservationStamp,
    PRE_OBSERVE_LEASE_WAIT_MS, agent_color_for_slot, evaluate_freshness, sanitize_agent_color,
    sanitize_agent_label, sanitize_single_line_text,
};
use crate::desktop::framebuffer::encode_rgba_as_jpeg_thumbnail;
use crate::desktop::session_manager::{
    DesktopSession, PreparedSemanticAction, SESSION_MANAGER, action_expects_visual_frame,
    action_uses_keyboard, format_action_label, is_mutating_desktop_action,
    redact_action_text_payload,
};
use crate::desktop::ui_tree::format_ui_tree_for_agent;
use crate::desktop::visual_diff::{
    PartialRegion, extract_region_sample_from_rgba, normalize_region,
};
use crate::store::config::CONFIG_STORE;
use crate::types::{
    ActionSource, AgentRunState, AgentRunStatus, AgentStepRecord, AgentStepStatus,
    AgentWindowTarget, AutonomyMode, CoopBoardKind, DesktopAction, HarnessMode, OcrFallbackMode,
    PendingApprovalItem, PendingApprovalKind, ProviderId, ScreenRegion, SessionStreamEvent,
    SpawnCoAgentSpec, TypeMethod, UiInspectOptions, UiInspectScope,
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use chrono::Utc;
use rand::Rng as _;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU16, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};
use subtle::ConstantTimeEq as _;
use tokio::sync::{oneshot, watch};
use zeroize::Zeroizing;

#[derive(Debug, Clone, Default)]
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
    /// Parent run ID when spawned via lead-agent `spawn_agents` (enforces strict depth-1).
    pub parent_run_id: Option<String>,
    /// Optional display label (auto-assigned `"Agent N"` when omitted).
    pub agent_label: Option<String>,
    /// Optional `#RRGGBB` accent color (auto-assigned from 8-color palette when omitted).
    pub agent_color: Option<String>,
    /// Optional pixel workspace region scoping this agent's work area.
    pub workspace_region: Option<ScreenRegion>,
    /// Optional saved host region name scoping this agent's work area.
    pub workspace_region_name: Option<String>,
    /// Optional target window metadata for window-scoped collaboration.
    pub target_window: Option<AgentWindowTarget>,
    /// Optional conversation thread ID (`ConversationThread.id`) to append this turn to.
    /// When `None`, reuses/creates the host's active thread (or inherits parent's thread for co-agents).
    pub thread_id: Option<String>,
    /// Optional earlier `ThreadMessage.id` quoted by this user prompt.
    pub reply_to_message_id: Option<String>,
    /// Optional co-agent label explicitly addressed via `@Agent N` in the composer.
    pub target_agent_label: Option<String>,
    /// When `true`, skips attaching this run to any interactive `ConversationThread` (used for
    /// background Region Watchers and automated Fleet dispatches so they never pollute manual chat).
    pub skip_thread: bool,
}

const MAX_AGENT_RUN_HISTORY: usize = 60;

/// Verified snapshot of an active, per-run Local Harness MCP grant issued by `AgentRunner`.
/// Strictly bound to a single live `LocalHarness` run and its owning `session_id`.
/// Never contains the raw grant token itself.
#[derive(Debug, Clone)]
pub struct HarnessMcpGrantInfo {
    pub run_id: String,
    pub session_id: String,
    pub parent_run_id: Option<String>,
    pub autonomy_mode: AutonomyMode,
    pub max_steps: u32,
    pub grid_overlay: bool,
    pub has_secret_goal: bool,
    pub can_spawn_agents: bool,
    pub agent_label: String,
    pub agent_color: String,
    pub workspace_region: Option<ScreenRegion>,
    pub target_window: Option<AgentWindowTarget>,
}

struct HarnessMcpGrant {
    token: Zeroizing<String>,
    info: HarnessMcpGrantInfo,
}

/// Result returned when a lead `LocalHarness` run calls `desktop_spawn_agents` over MCP.
#[derive(Debug, Clone)]
pub struct HarnessSpawnOutcome {
    pub spawned: Vec<AgentRunState>,
    pub skipped: Vec<String>,
    pub remaining_slots: usize,
    pub max_agents_per_session: u32,
}

struct HarnessMcpGrantGuard {
    run_id: String,
}

impl Drop for HarnessMcpGrantGuard {
    fn drop(&mut self) {
        AGENT_RUNNER.revoke_harness_mcp_grant(&self.run_id);
    }
}

struct PendingHarnessSpawnApprovalGuard {
    run_id: String,
    step_id: String,
    session: Arc<DesktopSession>,
    step_started: Instant,
    disarmed: bool,
}

impl Drop for PendingHarnessSpawnApprovalGuard {
    fn drop(&mut self) {
        if self.disarmed {
            return;
        }
        let cancelled = if let Ok(mut active) = AGENT_RUNNER.active_runs.lock() {
            if let Ok(mut approvals) = AGENT_RUNNER.pending_approvals.lock() {
                approvals.remove(&self.step_id);
            }
            if let Some(parent) = active.get_mut(&self.run_id) {
                let mut updated_step = None;
                if let Some(st) = parent.steps.iter_mut().find(|s| s.id == self.step_id) {
                    st.status = AgentStepStatus::Denied;
                    st.error = Some("Approval request cancelled (MCP client disconnected).".into());
                    st.duration_ms = Some(self.step_started.elapsed().as_millis() as u64);
                    updated_step = Some(st.clone());
                }
                if parent.pending_approval_step_id.as_deref() == Some(self.step_id.as_str()) {
                    parent.pending_approval_step_id = None;
                }
                if parent.status == AgentRunStatus::AwaitingApproval {
                    parent.status = AgentRunStatus::Running;
                }
                Some((updated_step, parent.clone()))
            } else {
                None
            }
        } else {
            None
        };
        AGENT_RUNNER.bump_revision();
        if let Some((step_opt, parent_clone)) = cancelled {
            if let Some(st) = step_opt {
                self.session
                    .broadcast_event(SessionStreamEvent::AgentStepUpdate {
                        run_id: self.run_id.clone(),
                        step: st,
                    });
            }
            self.session
                .broadcast_event(SessionStreamEvent::AgentRunUpdate { run: parent_clone });
        }
    }
}

struct ConstrainedChildScope {
    workspace_region: Option<ScreenRegion>,
    workspace_region_name: Option<String>,
    target_window: Option<AgentWindowTarget>,
}

struct PendingAgentApproval {
    session_id: String,
    host_id: String,
    host_name: String,
    run_id: String,
    label: String,
    action_summary: String,
    agent_label: Option<String>,
    agent_color: Option<String>,
    timestamp: String,
    tx: oneshot::Sender<bool>,
}

pub struct AgentRunner {
    server_port: AtomicU16,
    revision: AtomicU64,
    /// In-flight (or stopping) runs keyed by `run_id`; multiple agents may run concurrently on
    /// the same `session_id` (up to `agent.maxAgentsPerSession`, 1..=8). Finished runs are
    /// archived to `history` and removed from this map.
    active_runs: Mutex<HashMap<String, AgentRunState>>,
    history: Mutex<Vec<AgentRunState>>,
    /// Per-run abort watch senders `(session_id, tx)` keyed by `run_id`.
    abort_txs: Mutex<HashMap<String, (String, watch::Sender<bool>)>>,
    /// Pending Co-Pilot step approvals keyed by `step_id`.
    pending_approvals: Mutex<HashMap<String, PendingAgentApproval>>,
    /// Ephemeral per-run MCP grants for live `LocalHarness` MCP runs, keyed by `run_id`.
    /// Revoked immediately on finish, stop, panic/drop, or Vault Lock.
    harness_mcp_grants: Mutex<HashMap<String, HarnessMcpGrant>>,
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
            harness_mcp_grants: Mutex::new(HashMap::new()),
        }
    }

    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }

    fn bump_revision(&self) {
        self.revision.fetch_add(1, Ordering::Release);
    }

    /// Attributes a completed or in-flight MCP tool call to a live `AgentRunner` run,
    /// incrementing `AgentRunState.tool_call_count` and updating the linked thread message in RAM.
    pub fn increment_run_tool_calls(&self, run_id: &str) {
        let updated_snapshot = {
            let mut active = self.active_runs.lock().unwrap();
            let Some(run) = active.get_mut(run_id) else {
                return;
            };
            run.tool_call_count = run.tool_call_count.saturating_add(1);
            run.clone()
        };
        self.bump_revision();
        if let Some(ref tid) = updated_snapshot.thread_id {
            THREAD_STORE.upsert_assistant_message_for_run(tid, &updated_snapshot, false);
        }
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

    /// Returns all currently live (`Running` / `AwaitingApproval` / `Paused`) runs on `session_id`,
    /// ordered deterministically oldest-first by `(started_at, run_id)` so UI roster slots stay stable.
    pub fn list_active_runs_for_session(&self, session_id: &str) -> Vec<AgentRunState> {
        let mut runs: Vec<AgentRunState> = self
            .active_runs
            .lock()
            .unwrap()
            .values()
            .filter(|r| r.session_id == session_id && Self::is_live_status(r.status))
            .cloned()
            .collect();
        runs.sort_by(|a, b| a.started_at.cmp(&b.started_at).then_with(|| a.run_id.cmp(&b.run_id)));
        runs
    }

    pub fn count_live_runs_for_session(&self, session_id: &str) -> usize {
        self.active_runs
            .lock()
            .unwrap()
            .values()
            .filter(|r| r.session_id == session_id && Self::is_live_status(r.status))
            .count()
    }

    /// Backwards-compatible accessor: returns the newest live (or stopping) run for a specific
    /// session, if any.
    pub fn get_active_run_for_session(&self, session_id: &str) -> Option<AgentRunState> {
        let map = self.active_runs.lock().unwrap();
        map.values()
            .filter(|r| r.session_id == session_id && Self::is_live_status(r.status))
            .max_by(|a, b| a.started_at.cmp(&b.started_at).then_with(|| a.run_id.cmp(&b.run_id)))
            .or_else(|| {
                map.values()
                    .filter(|r| r.session_id == session_id)
                    .max_by(|a, b| a.started_at.cmp(&b.started_at).then_with(|| a.run_id.cmp(&b.run_id)))
            })
            .cloned()
    }

    /// Looks up a run by `run_id` across active runs and recent history.
    pub fn get_run_by_id(&self, run_id: &str) -> Option<AgentRunState> {
        if let Some(r) = self.active_runs.lock().unwrap().get(run_id).cloned() {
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
        runs.sort_by(|a, b| b.started_at.cmp(&a.started_at).then_with(|| b.run_id.cmp(&a.run_id)));
        runs
    }

    /// Backwards-compatible accessor: returns the active session's newest live run when present,
    /// otherwise the most recent live run across any session.
    pub fn get_active_run(&self) -> Option<AgentRunState> {
        let active_sid = SESSION_MANAGER.get_active_session().map(|s| s.id.clone());
        let map = self.active_runs.lock().unwrap();
        if let Some(ref sid) = active_sid
            && let Some(r) = map
                .values()
                .filter(|r| r.session_id == *sid && Self::is_live_status(r.status))
                .max_by(|a, b| a.started_at.cmp(&b.started_at).then_with(|| a.run_id.cmp(&b.run_id)))
        {
            return Some(r.clone());
        }
        map.values()
            .filter(|r| Self::is_live_status(r.status))
            .max_by(|a, b| a.started_at.cmp(&b.started_at).then_with(|| a.run_id.cmp(&b.run_id)))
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
                agent_label: p.agent_label.clone(),
                agent_color: p.agent_color.clone(),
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

    /// Stops ALL live runs targeting `session_id`, leaving all other concurrent sessions untouched.
    pub fn stop_run_for_session(&self, session_id: &str) -> Vec<AgentRunState> {
        let mut active = self.active_runs.lock().unwrap();
        let target_ids: Vec<String> = active
            .values()
            .filter(|r| r.session_id == session_id)
            .map(|r| r.run_id.clone())
            .collect();
        let mut stopped = Vec::new();
        for rid in target_ids {
            if let Some(r) = Self::stop_run_id_locked(
                &mut active,
                &self.abort_txs,
                &self.pending_approvals,
                &self.harness_mcp_grants,
                &rid,
            ) {
                stopped.push(r);
            }
        }
        drop(active);
        for r in &stopped {
            crate::mcp::sse::MCP_SSE_REGISTRY.remove_sessions_for_run(&r.run_id);
            if let Some(ref tid) = r.thread_id {
                THREAD_STORE.upsert_assistant_message_for_run(tid, r, false);
            }
        }
        if !stopped.is_empty() {
            self.bump_revision();
            Self::schedule_thread_store_persist();
        }
        stopped
    }

    /// Stops a specific run atomically by `run_id` — and if that run is a lead agent that spawned
    /// depth-1 children, cascades cleanly to its children under the same `active_runs` lock.
    pub fn stop_run_and_children_by_id(&self, run_id: &str) -> Vec<AgentRunState> {
        let mut active = self.active_runs.lock().unwrap();
        let mut target_ids = Vec::new();
        if active.contains_key(run_id) {
            target_ids.push(run_id.to_string());
        }
        for r in active.values() {
            if r.parent_run_id.as_deref() == Some(run_id) && r.run_id != run_id {
                target_ids.push(r.run_id.clone());
            }
        }
        let mut stopped = Vec::new();
        for rid in target_ids {
            if let Some(r) = Self::stop_run_id_locked(
                &mut active,
                &self.abort_txs,
                &self.pending_approvals,
                &self.harness_mcp_grants,
                &rid,
            ) {
                stopped.push(r);
            }
        }
        drop(active);
        for r in &stopped {
            crate::mcp::sse::MCP_SSE_REGISTRY.remove_sessions_for_run(&r.run_id);
            if let Some(ref tid) = r.thread_id {
                THREAD_STORE.upsert_assistant_message_for_run(tid, r, false);
            }
        }
        if !stopped.is_empty() {
            self.bump_revision();
            Self::schedule_thread_store_persist();
        }
        stopped
    }

    /// Stops a specific run atomically by `run_id` (cascading to its spawned children if any) and
    /// returns the stopped primary run state when present.
    pub fn stop_run_by_id(&self, run_id: &str) -> Option<AgentRunState> {
        let stopped = self.stop_run_and_children_by_id(run_id);
        stopped
            .iter()
            .find(|r| r.run_id == run_id)
            .cloned()
            .or_else(|| stopped.into_iter().next())
    }

    fn stop_run_id_locked(
        active: &mut HashMap<String, AgentRunState>,
        abort_txs: &Mutex<HashMap<String, (String, watch::Sender<bool>)>>,
        pending_approvals: &Mutex<HashMap<String, PendingAgentApproval>>,
        harness_mcp_grants: &Mutex<HashMap<String, HarnessMcpGrant>>,
        run_id: &str,
    ) -> Option<AgentRunState> {
        harness_mcp_grants.lock().unwrap().remove(run_id);
        if let Some((_, tx)) = abort_txs.lock().unwrap().remove(run_id) {
            let _ = tx.send(true);
        }
        {
            let mut approvals = pending_approvals.lock().unwrap();
            let keys: Vec<String> = approvals
                .iter()
                .filter(|(_, p)| p.run_id == run_id)
                .map(|(k, _)| k.clone())
                .collect();
            for k in keys {
                if let Some(p) = approvals.remove(&k) {
                    let _ = p.tx.send(false);
                }
            }
        }
        if let Some(run) = active.get_mut(run_id)
            && Self::is_live_status(run.status)
        {
            run.status = AgentRunStatus::Stopped;
            run.ended_at = Some(Utc::now().to_rfc3339());
            run.pending_approval_step_id = None;
            return Some(run.clone());
        }
        None
    }

    /// Stops ALL active runs across every session (used on Vault Lock, `dispose_all`, and
    /// `POST /api/agent/stop { "all": true }`).
    pub fn stop_all_runs(&self) -> Vec<AgentRunState> {
        let mut active = self.active_runs.lock().unwrap();
        self.harness_mcp_grants.lock().unwrap().clear();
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
        crate::mcp::sse::MCP_SSE_REGISTRY.remove_all_agent_sessions();
        for r in &stopped {
            if let Some(ref tid) = r.thread_id {
                THREAD_STORE.upsert_assistant_message_for_run(tid, r, false);
            }
        }
        if !stopped.is_empty() {
            self.bump_revision();
            Self::schedule_thread_store_persist();
        }
        stopped
    }

    fn schedule_thread_store_persist() {
        THREAD_STORE.schedule_persist();
    }

    /// Backwards-compatible stop: stops all live runs on the currently active session if present,
    /// otherwise stops all live runs on the most recently started live run's session.
    pub fn stop_run(&self) -> Option<AgentRunState> {
        self.stop_active_session_runs().into_iter().next()
    }

    /// Stops all live runs on the active session (or fallback session with the newest live run)
    /// and returns every stopped run state.
    pub fn stop_active_session_runs(&self) -> Vec<AgentRunState> {
        let target_sid = {
            let active_sid = SESSION_MANAGER.get_active_session().map(|s| s.id.clone());
            let map = self.active_runs.lock().unwrap();
            if let Some(sid) = active_sid
                && map
                    .values()
                    .any(|r| r.session_id == sid && Self::is_live_status(r.status))
            {
                Some(sid)
            } else {
                map.values()
                    .filter(|r| Self::is_live_status(r.status))
                    .max_by(|a, b| a.started_at.cmp(&b.started_at))
                    .map(|r| r.session_id.clone())
            }
        };
        target_sid
            .map(|sid| self.stop_run_for_session(&sid))
            .unwrap_or_default()
    }

    pub fn start_run(&self, input: StartAgentRunInput) -> Result<AgentRunState, String> {
        if CONFIG_STORE.is_vault_locked() {
            return Err("Unlock the Security Vault before starting an AI agent run.".into());
        }
        let execution_goal = input.goal.trim().to_string();
        if execution_goal.is_empty() {
            return Err("Goal prompt cannot be empty.".into());
        }
        // Never fall back to raw `execution_goal` when caller passed `Some(whitespace)` as a
        // redacted `display_goal` — use a safe redacted placeholder instead.
        let visible_goal = match input.display_goal.as_deref() {
            Some(raw) => {
                let t = raw.trim();
                if t.is_empty() {
                    "[Secret prompt]".to_string()
                } else {
                    t.to_string()
                }
            }
            None => execution_goal.clone(),
        };

        let session = SESSION_MANAGER
            .get_session(&input.session_id)
            .ok_or_else(|| format!("Session not found: {}", input.session_id))?;

        // Validate and normalize optional workspace region against live desktop bounds before locking.
        let (dw, dh) = session.dimensions();
        // When explicit pixel `workspace_region` is supplied, `resolve_region` ignores
        // `workspace_region_name`, so clear `workspace_region_name` to prevent storing unvalidated text.
        let workspace_region_name = if input.workspace_region.is_some() {
            None
        } else {
            input
                .workspace_region_name
                .as_deref()
                .map(|s| sanitize_single_line_text(s, 64))
                .filter(|s| !s.is_empty())
        };
        let resolved_region =
            session.resolve_region(input.workspace_region, workspace_region_name.as_deref())?;
        let workspace_region = match resolved_region {
            Some(r) => Some(normalize_region(
                PartialRegion {
                    x: r.x as f64,
                    y: r.y as f64,
                    width: r.width as f64,
                    height: r.height as f64,
                },
                dw,
                dh,
            )?),
            None => None,
        };
        let target_window = input.target_window.as_ref().map(AgentWindowTarget::sanitized);
        if let Some(ref tw) = target_window {
            if tw.hwnd == 0 {
                return Err("targetWindow.hwnd must be a positive window handle.".into());
            }
            if !session.get_info().window_control_supported {
                return Err(
                    "Window-scoped agents require Windows Sandbox or a connected Versyx Native v0.1.24+ host."
                        .into(),
                );
            }
        }
        let has_secret_goal = input.display_goal.is_some() || visible_goal != execution_goal;

        let cfg = CONFIG_STORE.get_config();
        let max_per_session = cfg
            .agent
            .max_agents_per_session
            .clamp(1, MAX_AGENTS_PER_SESSION_HARD_CAP) as usize;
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

        let custom_label = input
            .agent_label
            .as_deref()
            .map(sanitize_agent_label)
            .filter(|s| !s.is_empty());
        let custom_color = input
            .agent_color
            .as_deref()
            .and_then(sanitize_agent_color);
        let parent_run_id = input
            .parent_run_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from);
        let requested_thread_id = input
            .thread_id
            .as_deref()
            .filter(|s| !s.is_empty())
            .map(String::from);
        let reply_to_message_id = input
            .reply_to_message_id
            .as_deref()
            .filter(|s| !s.is_empty())
            .map(String::from);
        let target_agent_label = input
            .target_agent_label
            .as_deref()
            .map(sanitize_agent_label)
            .filter(|s| !s.is_empty());

        if let Some(ref tid) = requested_thread_id
            && !is_valid_thread_id(tid)
        {
            return Err("Invalid threadId.".into());
        }
        if let Some(ref rid) = reply_to_message_id
            && !is_valid_thread_id(rid)
        {
            return Err("Invalid replyToMessageId.".into());
        }

        // Never attach secret-parameter runs (`has_secret_goal`) or explicit background runs
        // (`skip_thread`) to plaintext `agent-threads.json` so neither secret inputs nor model
        // summaries echoing secrets can persist to disk or leak into future `<conversation_history>`.
        let attach_thread = !has_secret_goal && !input.skip_thread;

        let pre_resolved_thread_id = if attach_thread && parent_run_id.is_none() {
            if let Some(ref tid) = requested_thread_id {
                let Some(thr) = THREAD_STORE.get_thread(tid) else {
                    return Err(format!("Conversation thread not found: {tid}"));
                };
                if thr.host_id != session.host.id {
                    return Err(format!(
                        "Conversation thread {tid} belongs to a different remote host."
                    ));
                }
                if thr.archived {
                    return Err(format!(
                        "Conversation thread {tid} is archived. Unarchive it or start a new thread."
                    ));
                }
                if let Some(ref rid) = reply_to_message_id
                    && !thr.messages.iter().any(|m| m.id == *rid)
                {
                    return Err(format!(
                        "Reply target message {rid} not found in thread {tid}"
                    ));
                }
                Some(tid.clone())
            } else {
                Some(
                    THREAD_STORE
                        .ensure_active_thread_for_host_in_memory(&session.host.id)?
                        .id,
                )
            }
        } else {
            None
        };

        let use_harness_mcp = provider == ProviderId::LocalHarness
            && (cfg.providers.local_harness.mode == HarnessMode::Mcp
                || cfg.providers.local_harness.harness.is_mcp_only());

        let (abort_tx, abort_rx) = watch::channel(false);
        let mut run_state = {
            // Hold `active_runs` atomically across cap checks, depth-1 parent validation, slot
            // assignment, grant minting, and insertion to eliminate TOCTOU races.
            let mut active = self.active_runs.lock().unwrap();
            if session.is_disposed() {
                return Err(format!("Session {} has already been closed.", session.id));
            }
            let total_live = active.values().filter(|r| Self::is_live_status(r.status)).count();
            if total_live >= MAX_TOTAL_ACTIVE_AGENT_RUNS {
                return Err(format!(
                    "Maximum global active agent limit ({MAX_TOTAL_ACTIVE_AGENT_RUNS}) reached across all open sessions. Stop an existing agent run first."
                ));
            }
            let live_on_session: Vec<&AgentRunState> = active
                .values()
                .filter(|r| r.session_id == session.id && Self::is_live_status(r.status))
                .collect();
            if live_on_session.len() >= max_per_session {
                if max_per_session == 1 {
                    return Err(
                        "An AI agent run is already active on this session. Stop it before starting a new run."
                            .into(),
                    );
                }
                return Err(format!(
                    "Maximum concurrent agents ({max_per_session}) already active on this session. Stop an agent or raise the per-session limit in Settings."
                ));
            }
            let mut parent_thread_id = None;
            if let Some(ref pid) = parent_run_id {
                let Some(parent) = active.get(pid) else {
                    return Err(format!("Parent agent run not found or already finished: {pid}"));
                };
                if parent.session_id != session.id || !Self::is_live_status(parent.status) {
                    return Err("Parent agent run is no longer live on this session.".into());
                }
                if parent.parent_run_id.is_some() {
                    return Err(
                        "Co-agents cannot recursively spawn sub-agents (max delegation depth is 1)."
                            .into(),
                    );
                }
                if attach_thread {
                    parent_thread_id = parent.thread_id.clone();
                }
            }

            // Pick lowest unused slot 0..8 so colors and default "Agent N" labels remain distinct.
            let used_colors: HashSet<&str> = live_on_session
                .iter()
                .filter_map(|r| r.agent_color.as_deref())
                .collect();
            let used_labels: HashSet<&str> = live_on_session
                .iter()
                .filter_map(|r| r.agent_label.as_deref())
                .collect();
            let slot = (0..MAX_AGENTS_PER_SESSION_HARD_CAP as usize)
                .find(|&s| {
                    let def_col = agent_color_for_slot(s);
                    let def_lbl = format!("Agent {}", s + 1);
                    !used_colors.contains(def_col) && !used_labels.contains(def_lbl.as_str())
                })
                .unwrap_or(live_on_session.len() % MAX_AGENTS_PER_SESSION_HARD_CAP as usize);

            let agent_label = custom_label.unwrap_or_else(|| format!("Agent {}", slot + 1));
            let agent_color = custom_color.unwrap_or_else(|| agent_color_for_slot(slot).to_string());
            let resolved_tid = if attach_thread {
                pre_resolved_thread_id.clone().or(parent_thread_id)
            } else {
                None
            };
            let assistant_msg_id = resolved_tid
                .as_ref()
                .map(|_| format!("msg-{}", &uuid::Uuid::new_v4().to_string()[..8]));

            let run_state = AgentRunState {
                run_id: format!("run-{}", &uuid::Uuid::new_v4().to_string()[..8]),
                session_id: session.id.clone(),
                goal: visible_goal.clone(),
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
                parent_run_id: parent_run_id.clone(),
                agent_label: Some(agent_label),
                agent_color: Some(agent_color),
                workspace_region,
                workspace_region_name,
                target_window,
                stale_retries: 0,
                thread_id: resolved_tid,
                user_message_id: None,
                assistant_message_id: assistant_msg_id,
                reply_to_message_id: reply_to_message_id.clone(),
                tool_call_count: 0,
            };

            self.abort_txs
                .lock()
                .unwrap()
                .insert(run_state.run_id.clone(), (session.id.clone(), abort_tx));
            active.insert(run_state.run_id.clone(), run_state.clone());
            if use_harness_mcp {
                self.issue_harness_mcp_grant_locked(
                    &run_state,
                    grid_overlay,
                    has_secret_goal,
                    max_per_session as u32,
                );
            }
            run_state
        };

        // Append turn to `THREAD_STORE` in memory AFTER dropping `active_runs` (strictly acyclic
        // lock order, zero blocking disk I/O on Tokio/UI threads). Roll back cleanly if the
        // target thread was concurrently deleted or Vault Lock / stop fired mid-setup.
        let mut conversation_context = None;
        if let Some(ref resolved_thread_id) = run_state.thread_id {
            if parent_run_id.is_none() {
                match THREAD_STORE.append_user_message_in_memory(
                    resolved_thread_id,
                    &visible_goal,
                    reply_to_message_id.as_deref(),
                    target_agent_label.as_deref(),
                    Some(&run_state.run_id),
                ) {
                    Ok(user_msg) => {
                        conversation_context = THREAD_STORE.build_conversation_context(
                            resolved_thread_id,
                            Some(&user_msg.id),
                            user_msg.reply_to_message_id.as_deref(),
                        );
                        run_state.user_message_id = Some(user_msg.id);
                        run_state.reply_to_message_id = user_msg.reply_to_message_id;
                    }
                    Err(err) => {
                        let mut active = self.active_runs.lock().unwrap();
                        active.remove(&run_state.run_id);
                        self.harness_mcp_grants
                            .lock()
                            .unwrap()
                            .remove(&run_state.run_id);
                        self.abort_txs.lock().unwrap().remove(&run_state.run_id);
                        drop(active);
                        self.bump_revision();
                        return Err(err);
                    }
                }
            }

            // Re-verify run was not stopped and Vault was not locked during thread attachment.
            let aborted_during_start = {
                let mut active = self.active_runs.lock().unwrap();
                if CONFIG_STORE.is_vault_locked() {
                    active.remove(&run_state.run_id);
                    self.harness_mcp_grants
                        .lock()
                        .unwrap()
                        .remove(&run_state.run_id);
                    self.abort_txs.lock().unwrap().remove(&run_state.run_id);
                    true
                } else if let Some(entry) = active.get_mut(&run_state.run_id) {
                    if !Self::is_live_status(entry.status) {
                        true
                    } else {
                        entry.user_message_id = run_state.user_message_id.clone();
                        entry.reply_to_message_id = run_state.reply_to_message_id.clone();
                        false
                    }
                } else {
                    true
                }
            };
            if aborted_during_start {
                run_state.status = AgentRunStatus::Stopped;
                run_state.ended_at = Some(Utc::now().to_rfc3339());
                THREAD_STORE.upsert_assistant_message_for_run(
                    resolved_thread_id,
                    &run_state,
                    false,
                );
                Self::schedule_thread_store_persist();
                self.bump_revision();
                return Err("Agent run was stopped or Vault locked while starting.".into());
            }

            THREAD_STORE.upsert_assistant_message_for_run(resolved_thread_id, &run_state, false);
            Self::schedule_thread_store_persist();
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
                    conversation_context,
                    has_secret_goal,
                    use_harness_mcp,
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
        let Some(current) = active.get(&run.run_id) else {
            return;
        };
        if current.status == AgentRunStatus::Stopped && Self::is_live_status(run.status) {
            return;
        }
        let mut merged = run.clone();
        merged.tool_call_count = merged.tool_call_count.max(current.tool_call_count);
        active.insert(run.run_id.clone(), merged.clone());
        drop(active);
        self.bump_revision();
        if let Some(ref tid) = merged.thread_id {
            THREAD_STORE.upsert_assistant_message_for_run(tid, &merged, false);
        }
        session.broadcast_event(SessionStreamEvent::AgentRunUpdate { run: merged });
    }

    fn sync_step(&self, session: &DesktopSession, run: &mut AgentRunState, step: AgentStepRecord) {
        if let Some(existing) = run.steps.iter_mut().find(|s| s.id == step.id) {
            *existing = step.clone();
        } else {
            run.steps.push(step.clone());
        }
        let mut active = self.active_runs.lock().unwrap();
        let Some(current) = active.get(&run.run_id) else {
            return;
        };
        run.tool_call_count = run.tool_call_count.max(current.tool_call_count);
        if current.status == AgentRunStatus::Stopped && Self::is_live_status(run.status) {
            run.status = AgentRunStatus::Stopped;
            run.pending_approval_step_id = None;
            if run.ended_at.is_none() {
                run.ended_at = current.ended_at.clone();
            }
        }
        active.insert(run.run_id.clone(), run.clone());
        drop(active);
        self.bump_revision();
        if let Some(ref tid) = run.thread_id {
            THREAD_STORE.upsert_assistant_message_for_run(tid, run, false);
        }
        session.broadcast_event(SessionStreamEvent::AgentStepUpdate {
            run_id: run.run_id.clone(),
            step,
        });
    }

    fn build_peer_roster_summary(&self, session_id: &str, self_run_id: &str) -> Option<String> {
        let live_peers: Vec<AgentRunState> = {
            let active = self.active_runs.lock().unwrap();
            let mut peers: Vec<AgentRunState> = active
                .values()
                .filter(|r| {
                    r.session_id == session_id
                        && r.run_id != self_run_id
                        && Self::is_live_status(r.status)
                })
                .cloned()
                .collect();
            peers.sort_by(|a, b| a.started_at.cmp(&b.started_at));
            peers
        };

        let finished_children: Vec<AgentRunState> = {
            let hist = self.history.lock().unwrap();
            hist.iter()
                .filter(|r| {
                    r.session_id == session_id
                        && r.parent_run_id.as_deref() == Some(self_run_id)
                })
                .take(MAX_AGENTS_PER_SESSION_HARD_CAP as usize)
                .cloned()
                .collect()
        };

        if live_peers.is_empty() && finished_children.is_empty() {
            return None;
        }

        let mut lines = Vec::new();
        for p in live_peers {
            let lbl = p
                .agent_label
                .as_deref()
                .map(sanitize_agent_label)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "Peer".to_string());
            let goal_short = sanitize_single_line_text(&p.goal, 100);
            let scope = p
                .workspace_region
                .map(|r| format!(" region={}x{}@({},{})", r.width, r.height, r.x, r.y))
                .unwrap_or_default();
            lines.push(format!(
                "- {lbl} [live, {:?}, steps={}/{}]{scope}: {goal_short}",
                p.status,
                p.steps.len(),
                p.max_steps
            ));
        }
        for c in finished_children {
            let lbl = c
                .agent_label
                .as_deref()
                .map(sanitize_agent_label)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "Co-Agent".to_string());
            let outcome = c
                .final_summary
                .as_deref()
                .or(c.error.as_deref())
                .unwrap_or("finished");
            let outcome_short = sanitize_single_line_text(outcome, 120);
            lines.push(format!(
                "- {lbl} [finished, {:?}]: {outcome_short}",
                c.status
            ));
        }
        Some(lines.join("\n"))
    }

    fn spawn_agents_denial_reason(
        parent_run_id: Option<&str>,
        has_secret_goal: bool,
    ) -> Option<&'static str> {
        if parent_run_id.is_some() {
            Some("Co-agents cannot recursively spawn sub-agents (max delegation depth is 1).")
        } else if has_secret_goal {
            Some(
                "Multi-agent delegation is disabled on runs with secret parameters to prevent secret disclosure.",
            )
        } else {
            None
        }
    }

    fn session_and_total_live_counts(&self, session_id: &str) -> (usize, usize) {
        let active = self.active_runs.lock().unwrap();
        let mut on_session = 0usize;
        let mut total = 0usize;
        for r in active.values() {
            if Self::is_live_status(r.status) {
                total += 1;
                if r.session_id == session_id {
                    on_session += 1;
                }
            }
        }
        (on_session, total)
    }

    /// Returns `(remaining_slots, max_agents_per_session)` for `session_id` bounded by both the
    /// user-configured per-session cap (`1..=8`) and global `MAX_TOTAL_ACTIVE_AGENT_RUNS` (`16`).
    pub fn remaining_agent_slots_for_session(&self, session_id: &str) -> (usize, u32) {
        let max_per_session = CONFIG_STORE
            .get_config()
            .agent
            .max_agents_per_session
            .clamp(1, MAX_AGENTS_PER_SESSION_HARD_CAP);
        let (live_on_session, total_live) = self.session_and_total_live_counts(session_id);
        let remaining = (max_per_session as usize)
            .saturating_sub(live_on_session)
            .min(MAX_TOTAL_ACTIVE_AGENT_RUNS.saturating_sub(total_live));
        (remaining, max_per_session)
    }

    /// Issues an ephemeral 256-bit hex MCP grant token bound strictly to a live `LocalHarness` run.
    /// Called synchronously inside `start_run` while `active_runs` is held so there is zero
    /// startup race between run launch and MCP authentication.
    fn issue_harness_mcp_grant_locked(
        &self,
        run: &AgentRunState,
        grid_overlay: bool,
        has_secret_goal: bool,
        max_per_session: u32,
    ) -> Zeroizing<String> {
        let raw_bytes: [u8; 32] = rand::rng().random();
        let mut hex_tok = String::with_capacity(64);
        for b in raw_bytes {
            use std::fmt::Write as _;
            let _ = write!(&mut hex_tok, "{b:02x}");
        }
        let token = Zeroizing::new(hex_tok);
        let can_spawn_agents = run.parent_run_id.is_none()
            && !has_secret_goal
            && run.autonomy_mode != AutonomyMode::Ask
            && max_per_session > 1;
        let info = HarnessMcpGrantInfo {
            run_id: run.run_id.clone(),
            session_id: run.session_id.clone(),
            parent_run_id: run.parent_run_id.clone(),
            autonomy_mode: run.autonomy_mode,
            max_steps: run.max_steps,
            grid_overlay,
            has_secret_goal,
            can_spawn_agents,
            agent_label: run
                .agent_label
                .clone()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "Agent".to_string()),
            agent_color: run
                .agent_color
                .clone()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| agent_color_for_slot(0).to_string()),
            workspace_region: run.workspace_region,
            target_window: run.target_window.clone(),
        };
        self.harness_mcp_grants.lock().unwrap().insert(
            run.run_id.clone(),
            HarnessMcpGrant {
                token: token.clone(),
                info,
            },
        );
        token
    }

    fn get_harness_mcp_token(&self, run_id: &str) -> Option<Zeroizing<String>> {
        self.harness_mcp_grants
            .lock()
            .unwrap()
            .get(run_id)
            .map(|g| g.token.clone())
    }

    pub fn revoke_harness_mcp_grant(&self, run_id: &str) {
        if let Ok(mut grants) = self.harness_mcp_grants.lock() {
            grants.remove(run_id);
        }
        crate::mcp::sse::MCP_SSE_REGISTRY.remove_sessions_for_run(run_id);
    }

    fn region_contained_in_parent(inner: ScreenRegion, outer: ScreenRegion) -> bool {
        let inner_r = inner.x.saturating_add(inner.width);
        let inner_b = inner.y.saturating_add(inner.height);
        let outer_r = outer.x.saturating_add(outer.width);
        let outer_b = outer.y.saturating_add(outer.height);
        inner.x >= outer.x && inner.y >= outer.y && inner_r <= outer_r && inner_b <= outer_b
    }

    /// Enforces that depth-1 co-agents cannot widen or escape a workspace region or target window
    /// assigned to their lead parent run. Unspecified child bounds inherit the parent's bounds.
    fn constrain_child_scope_to_parent(
        session: &DesktopSession,
        parent_region: Option<ScreenRegion>,
        parent_window: Option<&AgentWindowTarget>,
        spec_region: Option<ScreenRegion>,
        spec_region_name: Option<String>,
        spec_window: Option<AgentWindowTarget>,
    ) -> Result<ConstrainedChildScope, String> {
        let (dw, dh) = session.dimensions();
        let (workspace_region, workspace_region_name) = match parent_region {
            Some(pr) => {
                let explicit_or_named = if spec_region.is_some() || spec_region_name.is_some() {
                    session.resolve_region(spec_region, spec_region_name.as_deref())?
                } else {
                    None
                };
                match explicit_or_named {
                    Some(r) => {
                        let norm = normalize_region(
                            PartialRegion {
                                x: r.x as f64,
                                y: r.y as f64,
                                width: r.width as f64,
                                height: r.height as f64,
                            },
                            dw,
                            dh,
                        )?;
                        if !Self::region_contained_in_parent(norm, pr) {
                            return Err(format!(
                                "Child workspaceRegion ({}x{} at {},{}) exceeds lead agent's assigned workspace ({}x{} at {},{}).",
                                norm.width,
                                norm.height,
                                norm.x,
                                norm.y,
                                pr.width,
                                pr.height,
                                pr.x,
                                pr.y
                            ));
                        }
                        (Some(norm), None)
                    }
                    None => (Some(pr), None),
                }
            }
            None => (spec_region, spec_region_name),
        };

        let target_window = match parent_window {
            Some(pw) => match spec_window {
                Some(sw) => {
                    if sw.hwnd != pw.hwnd {
                        return Err(format!(
                            "Child targetWindow hwnd {} differs from lead agent's pinned target window hwnd {}.",
                            sw.hwnd, pw.hwnd
                        ));
                    }
                    Some(sw)
                }
                None => Some(pw.clone()),
            },
            None => spec_window,
        };

        Ok(ConstrainedChildScope {
            workspace_region,
            workspace_region_name,
            target_window,
        })
    }

    /// Constant-time verification of a per-run `/mcp/agent` grant token.
    /// Fails closed when the Vault is locked, the token is invalid/revoked, or the owning run is
    /// no longer live.
    pub fn verify_harness_mcp_token(&self, token: &str) -> Option<HarnessMcpGrantInfo> {
        if CONFIG_STORE.is_vault_locked()
            || token.len() != 64
            || !token.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return None;
        }
        let token_bytes = token.as_bytes();
        let matched = {
            let grants = self.harness_mcp_grants.lock().unwrap();
            let mut found: Option<HarnessMcpGrantInfo> = None;
            for g in grants.values() {
                if g.token.len() == token_bytes.len()
                    && bool::from(g.token.as_bytes().ct_eq(token_bytes))
                {
                    found = Some(g.info.clone());
                }
            }
            found
        }?;

        // Ensure the owning run is still live in `active_runs` (rejects stopped/finished runs).
        let still_live = {
            let active = self.active_runs.lock().unwrap();
            active
                .get(&matched.run_id)
                .is_some_and(|r| Self::is_live_status(r.status))
        };
        if !still_live {
            self.revoke_harness_mcp_grant(&matched.run_id);
            return None;
        }

        // Refresh dynamic `can_spawn_agents` against live `maxAgentsPerSession` config so lowering
        // the slider to 1 immediately disables spawning mid-run.
        let max_per_session = CONFIG_STORE
            .get_config()
            .agent
            .max_agents_per_session
            .clamp(1, MAX_AGENTS_PER_SESSION_HARD_CAP);
        let mut out = matched;
        out.can_spawn_agents = out.parent_run_id.is_none()
            && !out.has_secret_goal
            && out.autonomy_mode != AutonomyMode::Ask
            && max_per_session > 1;
        Some(out)
    }

    /// Executes `desktop_spawn_agents` on behalf of a verified live depth-0 `LocalHarness` lead
    /// run, enforcing depth-1, secret-goal, Ask-mode, `maxAgentsPerSession`, global cap, and
    /// `Confirm` Co-Pilot operator approval (inheriting `Confirm` on spawned children).
    pub async fn spawn_co_agents_from_harness_mcp(
        &self,
        grant: &HarnessMcpGrantInfo,
        agents: Vec<SpawnCoAgentSpec>,
        extra_truncated: usize,
    ) -> Result<HarnessSpawnOutcome, String> {
        if CONFIG_STORE.is_vault_locked() {
            return Err("Unlock the Security Vault before spawning co-agents.".into());
        }
        if let Some(msg) =
            Self::spawn_agents_denial_reason(grant.parent_run_id.as_deref(), grant.has_secret_goal)
        {
            return Err(msg.to_string());
        }
        if grant.autonomy_mode == AutonomyMode::Ask {
            return Err("Ask mode is read-only — spawning co-agents is disabled.".into());
        }
        let Some(session) = SESSION_MANAGER.get_session(&grant.session_id) else {
            return Err(format!("Session not found: {}", grant.session_id));
        };

        let max_per_session = CONFIG_STORE
            .get_config()
            .agent
            .max_agents_per_session
            .clamp(1, MAX_AGENTS_PER_SESSION_HARD_CAP);
        let (live_on_session, total_live) = self.session_and_total_live_counts(&grant.session_id);
        let remaining = (max_per_session as usize)
            .saturating_sub(live_on_session)
            .min(MAX_TOTAL_ACTIVE_AGENT_RUNS.saturating_sub(total_live));
        if max_per_session <= 1 || remaining == 0 {
            let msg = if max_per_session <= 1 {
                "Multi-agent delegation is disabled when maxAgentsPerSession is set to 1."
                    .to_string()
            } else if MAX_TOTAL_ACTIVE_AGENT_RUNS.saturating_sub(total_live) == 0 {
                format!(
                    "Maximum global active agent limit ({MAX_TOTAL_ACTIVE_AGENT_RUNS}) reached across all open sessions."
                )
            } else {
                format!(
                    "No free agent slots remaining on this session (limit: {max_per_session})."
                )
            };
            return Err(msg);
        }

        let requested_count = agents.len();
        let planned: Vec<SpawnCoAgentSpec> = agents.into_iter().take(remaining).collect();
        if planned.is_empty() {
            return Err(
                "desktop_spawn_agents requires at least 1 valid co-agent specification.".into(),
            );
        }
        let truncated_by_cap = requested_count
            .saturating_sub(planned.len())
            .saturating_add(extra_truncated);

        let preview_names: Vec<String> = planned
            .iter()
            .enumerate()
            .map(|(idx, sp)| {
                sp.label
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .map(String::from)
                    .unwrap_or_else(|| format!("Co-Agent {}", idx + 1))
            })
            .collect();
        let spawn_summary = format!(
            "Spawn {} co-agent{}: {}",
            planned.len(),
            if planned.len() == 1 { "" } else { "s" },
            preview_names.join(", ")
        );
        let (preview_action, _) =
            DesktopAction::SpawnAgents { agents: planned.clone() }.prepare_for_preview();

        let step_started = Instant::now();
        let step_id = format!("step-{}", &uuid::Uuid::new_v4().to_string()[..8]);
        let step_ts = Utc::now().to_rfc3339();
        let is_confirm = grant.autonomy_mode == AutonomyMode::Confirm;

        // Atomically verify liveness + active grant, reject overlapping Confirm spawn waits,
        // allocate `step_number`, push the step, and register `pending_approvals` under ONE lock.
        let (mut abort_rx, mut step, confirm_rx, initial_parent_snapshot) = {
            let mut active = self.active_runs.lock().unwrap();
            let has_grant = self
                .harness_mcp_grants
                .lock()
                .unwrap()
                .contains_key(&grant.run_id);
            let Some(parent) = active.get_mut(&grant.run_id) else {
                return Err("Lead harness run is no longer active.".into());
            };
            if !Self::is_live_status(parent.status) || !has_grant {
                return Err("Lead harness run is no longer active.".into());
            }
            if is_confirm && parent.pending_approval_step_id.is_some() {
                return Err(
                    "Another desktop_spawn_agents approval is already pending for this run. Wait for the operator to resolve it first."
                        .into(),
                );
            }
            let abort_rx = self
                .abort_txs
                .lock()
                .unwrap()
                .get(&grant.run_id)
                .map(|(_, tx)| tx.subscribe())
                .ok_or_else(|| "Lead harness run is no longer active.".to_string())?;
            let step_num = (parent.steps.len() as u32).saturating_add(1);
            let step = AgentStepRecord {
                id: step_id.clone(),
                step_number: step_num,
                timestamp: step_ts.clone(),
                status: if is_confirm {
                    AgentStepStatus::AwaitingApproval
                } else {
                    AgentStepStatus::Executing
                },
                thought: Some("Delegating subtasks via desktop_spawn_agents MCP tool.".into()),
                assistant_text: None,
                action: Some(preview_action),
                action_summary: Some(spawn_summary.clone()),
                screenshot_data_url: None,
                duration_ms: None,
                error: None,
            };
            parent.steps.push(step.clone());
            let confirm_rx = if is_confirm {
                parent.status = AgentRunStatus::AwaitingApproval;
                parent.pending_approval_step_id = Some(step_id.clone());
                let (tx, rx) = oneshot::channel();
                self.pending_approvals.lock().unwrap().insert(
                    step_id.clone(),
                    PendingAgentApproval {
                        session_id: session.id.clone(),
                        host_id: session.host.id.clone(),
                        host_name: session.host.name.clone(),
                        run_id: grant.run_id.clone(),
                        label: format!("Co-Pilot Step {}", step.step_number),
                        action_summary: spawn_summary.clone(),
                        agent_label: Some(grant.agent_label.clone()),
                        agent_color: Some(grant.agent_color.clone()),
                        timestamp: step_ts,
                        tx,
                    },
                );
                Some(rx)
            } else {
                None
            };
            (abort_rx, step, confirm_rx, parent.clone())
        };

        // Arm cancellation guard BEFORE any `.await` so Axum request cancellation/client disconnect
        // during Confirm approval wait never leaks zombie entries in `pending_approvals` or leaves
        // the lead run stuck in `AwaitingApproval`.
        let mut approval_guard = is_confirm.then(|| PendingHarnessSpawnApprovalGuard {
            run_id: grant.run_id.clone(),
            step_id: step_id.clone(),
            session: session.clone(),
            step_started,
            disarmed: false,
        });

        self.bump_revision();
        session.broadcast_event(SessionStreamEvent::AgentStepUpdate {
            run_id: grant.run_id.clone(),
            step: step.clone(),
        });
        session.broadcast_event(SessionStreamEvent::AgentRunUpdate {
            run: initial_parent_snapshot,
        });

        let update_parent_step = |step_snapshot: &AgentStepRecord,
                                  new_status: Option<AgentRunStatus>,
                                  pending_step: Option<Option<String>>| {
            let mut active = self.active_runs.lock().unwrap();
            let Some(parent) = active.get_mut(&grant.run_id) else {
                return;
            };
            if let Some(existing) = parent.steps.iter_mut().find(|s| s.id == step_snapshot.id) {
                *existing = step_snapshot.clone();
            } else {
                parent.steps.push(step_snapshot.clone());
            }
            if let Some(st) = new_status
                && parent.status != AgentRunStatus::Stopped
            {
                parent.status = st;
            }
            if let Some(ps) = pending_step {
                parent.pending_approval_step_id = ps;
            }
            let parent_clone = parent.clone();
            drop(active);
            self.bump_revision();
            session.broadcast_event(SessionStreamEvent::AgentStepUpdate {
                run_id: grant.run_id.clone(),
                step: step_snapshot.clone(),
            });
            session.broadcast_event(SessionStreamEvent::AgentRunUpdate { run: parent_clone });
        };

        if let Some(rx) = confirm_rx {
            session.broadcast_event(SessionStreamEvent::AgentHud {
                text: format!("Co-Pilot awaiting approval: {spawn_summary}"),
                kind: "warning".into(),
                timestamp: Utc::now().timestamp_millis(),
            });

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

            if let Some(ref mut g) = approval_guard {
                g.disarmed = true;
            }
            self.pending_approvals.lock().unwrap().remove(&step_id);
            self.bump_revision();

            if !approved || *abort_rx.borrow() {
                let was_abort = *abort_rx.borrow();
                let err_msg = if was_abort {
                    "Stopped by user.".to_string()
                } else {
                    "Action denied by operator.".to_string()
                };
                step.status = AgentStepStatus::Denied;
                step.error = Some(err_msg.clone());
                step.duration_ms = Some(step_started.elapsed().as_millis() as u64);
                update_parent_step(
                    &step,
                    Some(if was_abort {
                        AgentRunStatus::Stopped
                    } else {
                        AgentRunStatus::Running
                    }),
                    Some(None),
                );
                return Err(err_msg);
            }

            step.status = AgentStepStatus::Executing;
            update_parent_step(&step, Some(AgentRunStatus::Running), Some(None));
        }

        let mut spawned = Vec::new();
        let mut skipped = Vec::new();
        if truncated_by_cap > 0 {
            skipped.push(format!(
                "Truncated {truncated_by_cap} extra co-agent spec(s) to respect maxAgentsPerSession={max_per_session}"
            ));
        }
        for spec in planned {
            if *abort_rx.borrow() || CONFIG_STORE.is_vault_locked() {
                break;
            }
            let child_scope = match Self::constrain_child_scope_to_parent(
                &session,
                grant.workspace_region,
                grant.target_window.as_ref(),
                spec.workspace_region,
                spec.workspace_region_name,
                spec.target_window,
            ) {
                Ok(v) => v,
                Err(e) => {
                    skipped.push(e);
                    continue;
                }
            };
            let child_steps = spec
                .max_steps
                .unwrap_or(grant.max_steps)
                .clamp(1, grant.max_steps);
            match self.start_run(StartAgentRunInput {
                session_id: grant.session_id.clone(),
                goal: spec.goal,
                display_goal: None,
                provider: Some(ProviderId::LocalHarness),
                // Strictly inherit parent autonomy mode — never escalate Confirm -> Autonomous.
                autonomy_mode: Some(grant.autonomy_mode),
                max_steps: Some(child_steps),
                grid_overlay: Some(grant.grid_overlay),
                parent_run_id: Some(grant.run_id.clone()),
                agent_label: spec.label,
                agent_color: None,
                workspace_region: child_scope.workspace_region,
                workspace_region_name: child_scope.workspace_region_name,
                target_window: child_scope.target_window,
                ..Default::default()
            }) {
                Ok(child) => spawned.push(child),
                Err(e) => skipped.push(e),
            }
        }

        if *abort_rx.borrow() {
            step.status = AgentStepStatus::Denied;
            step.error = Some("Stopped by user.".into());
            step.duration_ms = Some(step_started.elapsed().as_millis() as u64);
            update_parent_step(&step, Some(AgentRunStatus::Stopped), Some(None));
            return Err("Stopped by user.".into());
        }

        if spawned.is_empty() {
            let err_msg = if skipped.is_empty() {
                "No co-agents could be spawned.".to_string()
            } else {
                skipped.join("; ")
            };
            step.status = AgentStepStatus::Error;
            step.error = Some(err_msg.clone());
            step.duration_ms = Some(step_started.elapsed().as_millis() as u64);
            update_parent_step(&step, None, None);
            return Err(err_msg);
        }

        let launched_labels: Vec<String> = spawned
            .iter()
            .map(|c| {
                let lbl = c.agent_label.as_deref().unwrap_or(&c.run_id);
                format!("{lbl} ({})", c.run_id)
            })
            .collect();
        let mut outcome_msg = format!("Spawned: {}", launched_labels.join(", "));
        if !skipped.is_empty() {
            outcome_msg.push_str(&format!(" (skipped: {})", skipped.join("; ")));
        }
        step.status = AgentStepStatus::Completed;
        step.assistant_text = Some(outcome_msg);
        step.duration_ms = Some(step_started.elapsed().as_millis() as u64);
        update_parent_step(&step, None, None);

        let (remaining_after, max_after) = self.remaining_agent_slots_for_session(&grant.session_id);
        Ok(HarnessSpawnOutcome {
            spawned,
            skipped,
            remaining_slots: remaining_after,
            max_agents_per_session: max_after,
        })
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
        conversation_context: Option<String>,
        has_secret_goal: bool,
        use_harness_mcp: bool,
        grid_overlay: bool,
        ui_automation_for_agent: bool,
        step_delay_ms: u64,
        screenshot_max_width: u32,
        mut abort_rx: watch::Receiver<bool>,
    ) {
        let acquired_auto_mode = if run.autonomy_mode == AutonomyMode::Autonomous {
            session.enter_autonomous_control_mode();
            true
        } else {
            false
        };

        // Single-ownership RAII guard ensures ref-counted control mode restoration (at most once,
        // even across panics) and run finalization on cancellation/unwind.
        let mut cleanup_guard = RunCleanupGuard {
            session: session.clone(),
            acquired_auto_mode,
            run_id: run.run_id.clone(),
            finished: false,
        };

        let cfg = CONFIG_STORE.get_config();

        if use_harness_mcp {
            let _grant_guard = HarnessMcpGrantGuard {
                run_id: run.run_id.clone(),
            };
            // Abort early before writing temp MCP configs or spawning any CLI child process if
            // the run was already stopped before `execute_run_loop` was scheduled.
            let grant_token = if *abort_rx.borrow() {
                None
            } else {
                self.get_harness_mcp_token(&run.run_id)
            };
            let Some(grant_token) = grant_token else {
                drop(_grant_guard);
                run.status = AgentRunStatus::Stopped;
                run.ended_at = Some(Utc::now().to_rfc3339());
                cleanup_guard.release_auto_mode_once();
                self.finish_run(&session, &mut run);
                cleanup_guard.finished = true;
                return;
            };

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
            let (remaining_slots, max_agents) =
                self.remaining_agent_slots_for_session(&session.id);
            let can_spawn_via_mcp = run.parent_run_id.is_none()
                && !has_secret_goal
                && run.autonomy_mode != AutonomyMode::Ask
                && max_agents > 1
                && remaining_slots > 0;
            let coop_ctx = harness::HarnessCoopPromptContext {
                agent_label: run
                    .agent_label
                    .clone()
                    .unwrap_or_else(|| "Agent 1".to_string()),
                agent_color: run
                    .agent_color
                    .clone()
                    .unwrap_or_else(|| agent_color_for_slot(0).to_string()),
                is_child: run.parent_run_id.is_some(),
                has_secret_goal,
                can_spawn_agents: can_spawn_via_mcp,
                remaining_slots,
                max_agents,
                workspace_region: run.workspace_region,
                target_window: run.target_window.clone(),
                conversation_context: conversation_context.clone(),
            };

            let res = harness::run_harness_mcp_task_with_coop(
                &session.id,
                &session.host.name,
                dw,
                dh,
                &execution_goal,
                port,
                Some(grant_token.as_str()),
                Some(&coop_ctx),
                run.autonomy_mode == AutonomyMode::Ask,
                ui_automation_for_agent,
                Some(on_line),
                abort_rx.clone(),
            )
            .await;

            // Preserve any delegation steps (e.g. `desktop_spawn_agents`) and MCP tool counts
            // appended to `active_runs` while the harness process was executing.
            if let Some((live_steps, live_tools)) = self
                .active_runs
                .lock()
                .unwrap()
                .get(&run.run_id)
                .map(|r| (r.steps.clone(), r.tool_call_count))
            {
                run.steps = live_steps;
                run.tool_call_count = run.tool_call_count.max(live_tools);
            }
            drop(_grant_guard);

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
            cleanup_guard.release_auto_mode_once();
            self.finish_run(&session, &mut run);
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

        let mut step_num: u32 = 0;
        let mut step_stale_retries: u32 = 0;
        let mut retry_same_step = false;

        loop {
            if retry_same_step {
                retry_same_step = false;
            } else {
                step_num += 1;
                step_stale_retries = 0;
                if step_num > max_steps {
                    break;
                }
            }

            if *abort_rx.borrow() {
                run.status = AgentRunStatus::Stopped;
                break;
            }

            // Pre-observation barrier: if a peer currently holds `input_lease`, wait cleanly
            // until the peer's mutation + frame-settle barrier finish so we never snapshot mid-action.
            session
                .coop()
                .wait_for_idle_before_observe(
                    Some(abort_rx.clone()),
                    Duration::from_millis(PRE_OBSERVE_LEASE_WAIT_MS),
                )
                .await;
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

            // Capture PNG + exact encoded `Arc<RgbaFrame>` + pre-frame `input_epoch` atomically
            // so `obs_stamp`, `thumb_url`, and the LLM image always describe the exact same frame.
            let (shot, obs_frame, obs_epoch) = match session
                .capture_screenshot_with_frame(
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
                Ok(triple) => triple,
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
            // Store compact 480px JPEG thumbnail (q=65) + extract off-thread workspace_region
            // pixel sample from the EXACT same `obs_frame` used to encode `shot`.
            // For window-scoped runs without an explicit `workspace_region`, resolve the target
            // window's current live rect so disjoint window pairs also use fast-path freshness.
            let obs_frame_seq = obs_frame.seq;
            let obs_region = if let Some(reg) = run.workspace_region {
                Some(reg)
            } else if let Some(ref tw) = run.target_window {
                let mut win_abort_rx = abort_rx.clone();
                let list_opt = tokio::select! {
                    r = session.list_remote_windows() => Some(r),
                    _ = async {
                        loop {
                            if *win_abort_rx.borrow() { break; }
                            if win_abort_rx.changed().await.is_err() {
                                std::future::pending::<()>().await;
                            }
                        }
                    } => None,
                };
                list_opt
                    .and_then(Result::ok)
                    .and_then(|wins| {
                        wins.into_iter()
                            .find(|w| w.hwnd == tw.hwnd && !w.minimized)
                    })
                    .map(|w| w.rect)
            } else {
                None
            };
            let (obs_dw, obs_dh) = session.dimensions();
            let (thumb_url, obs_region_sample) = tokio::task::spawn_blocking(move || {
                let thumb = encode_rgba_as_jpeg_thumbnail(&obs_frame, 480, 65)
                    .ok()
                    .map(|jpg| format!("data:image/jpeg;base64,{}", STANDARD.encode(jpg)));
                let sample = obs_region.map(|reg| {
                    extract_region_sample_from_rgba(&obs_frame, obs_dw, obs_dh, reg)
                });
                (thumb, sample)
            })
            .await
            .unwrap_or((None, None));
            let obs_stamp = ObservationStamp {
                input_epoch: obs_epoch,
                frame_seq: obs_frame_seq,
                region_sample: obs_region_sample,
                region: obs_region,
            };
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
            let max_per_session = CONFIG_STORE
                .get_config()
                .agent
                .max_agents_per_session
                .clamp(1, MAX_AGENTS_PER_SESSION_HARD_CAP);
            let (live_on_session, total_live) = self.session_and_total_live_counts(&session.id);
            let remaining_agent_slots = (max_per_session as usize)
                .saturating_sub(live_on_session)
                .min(MAX_TOTAL_ACTIVE_AGENT_RUNS.saturating_sub(total_live))
                as u32;
            let can_spawn_agents = run.parent_run_id.is_none()
                && !has_secret_goal
                && max_per_session > 1
                && run.autonomy_mode != AutonomyMode::Ask;
            let peer_roster_summary = self.build_peer_roster_summary(&session.id, &run.run_id);
            let board_xml_live = session.coop().format_board_xml();
            let show_coop_identity = live_on_session > 1
                || run.parent_run_id.is_some()
                || peer_roster_summary.is_some()
                || board_xml_live.is_some();
            let can_post_note = !has_secret_goal
                && run.autonomy_mode != AutonomyMode::Ask
                && (max_per_session > 1 || live_on_session > 1 || board_xml_live.is_some());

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
                can_spawn_agents,
                remaining_agent_slots,
                agent_label: if show_coop_identity {
                    run.agent_label.clone()
                } else {
                    None
                },
                workspace_region: run.workspace_region,
                target_window: run.target_window.clone(),
                peer_roster_summary,
                coop_board_xml: if live_on_session > 1 || board_xml_live.is_some() {
                    board_xml_live
                } else {
                    None
                },
                can_post_note,
                conversation_context: conversation_context.clone(),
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

            let safe_initial_action = if has_secret_goal
                || session.is_action_password_sensitive_for_session(&action)
            {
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

            if let DesktopAction::PostNote {
                kind,
                target,
                message,
            } = action
            {
                if has_secret_goal {
                    let msg = "Posting to the Shared Coordination Board is disabled on runs with secret parameters to prevent secret disclosure.".to_string();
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
                let author_label = run
                    .agent_label
                    .as_deref()
                    .unwrap_or("Agent")
                    .to_string();
                let author_color = run
                    .agent_color
                    .as_deref()
                    .unwrap_or("#22c55e")
                    .to_string();
                let board_res = match kind {
                    CoopBoardKind::Claim => {
                        let tgt = target.as_deref().unwrap_or("");
                        session
                            .coop()
                            .claim_board_target(
                                &run.run_id,
                                &author_label,
                                &author_color,
                                tgt,
                                run.workspace_region.or(obs_region),
                                (!message.is_empty()).then_some(message.as_str()),
                            )
                            .map(|c| format!("Claimed \"{}\"", c.target_key))
                    }
                    CoopBoardKind::Done => {
                        let tgt = target.as_deref().unwrap_or("");
                        session
                            .coop()
                            .complete_board_claim(
                                Some(&run.run_id),
                                &author_label,
                                &author_color,
                                tgt,
                                (!message.is_empty()).then_some(message.as_str()),
                            )
                            .map(|released| {
                                if released {
                                    format!("Released claim \"{tgt}\"")
                                } else {
                                    format!("Posted completion for \"{tgt}\"")
                                }
                            })
                    }
                    CoopBoardKind::Note | CoopBoardKind::Operator => session
                        .coop()
                        .post_board_note(
                            Some(&run.run_id),
                            &author_label,
                            &author_color,
                            CoopBoardKind::Note,
                            target.as_deref(),
                            &message,
                        )
                        .map(|e| format!("Posted board note: {}", e.message)),
                };
                match board_res {
                    Ok(summary_out) => {
                        session.broadcast_coop_board_update();
                        step.action_summary = Some(summary_out.clone());
                        step.status = AgentStepStatus::Completed;
                        step.duration_ms = Some(step_started.elapsed().as_millis() as u64);
                        self.sync_step(&session, &mut run, step);
                        history.push(HistoryEntry {
                            step_number: step_num,
                            action_summary: action_label,
                            thought: turn.thought,
                            result: summary_out,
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

            if let DesktopAction::SpawnAgents { agents } = action {
                let deny_reason = Self::spawn_agents_denial_reason(
                    run.parent_run_id.as_deref(),
                    has_secret_goal,
                );

                if let Some(msg) = deny_reason {
                    let msg = msg.to_string();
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

                let max_per_session = CONFIG_STORE
                    .get_config()
                    .agent
                    .max_agents_per_session
                    .clamp(1, MAX_AGENTS_PER_SESSION_HARD_CAP)
                    as usize;
                let (live_count, total_live) = self.session_and_total_live_counts(&session.id);
                let remaining = max_per_session
                    .saturating_sub(live_count)
                    .min(MAX_TOTAL_ACTIVE_AGENT_RUNS.saturating_sub(total_live));
                if max_per_session <= 1 || remaining == 0 {
                    let msg = if max_per_session <= 1 {
                        "Multi-agent delegation is disabled when maxAgentsPerSession is set to 1."
                            .to_string()
                    } else if MAX_TOTAL_ACTIVE_AGENT_RUNS.saturating_sub(total_live) == 0 {
                        format!(
                            "Maximum global active agent limit ({MAX_TOTAL_ACTIVE_AGENT_RUNS}) reached across all open sessions."
                        )
                    } else {
                        format!(
                            "No free agent slots remaining on this session (limit: {max_per_session})."
                        )
                    };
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

                let planned: Vec<SpawnCoAgentSpec> = agents.into_iter().take(remaining).collect();
                if planned.is_empty() {
                    let msg = "spawn_agents requires at least 1 valid co-agent specification.".to_string();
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
                let preview_names: Vec<String> = planned
                    .iter()
                    .enumerate()
                    .map(|(idx, sp)| {
                        sp.label
                            .as_deref()
                            .filter(|s| !s.is_empty())
                            .map(String::from)
                            .unwrap_or_else(|| format!("Co-Agent {}", idx + 1))
                    })
                    .collect();
                let spawn_summary = format!(
                    "Spawn {} co-agent{}: {}",
                    planned.len(),
                    if planned.len() == 1 { "" } else { "s" },
                    preview_names.join(", ")
                );
                let (preview_action, _) =
                    DesktopAction::SpawnAgents { agents: planned.clone() }.prepare_for_preview();
                step.action = Some(preview_action);
                step.action_summary = Some(spawn_summary.clone());

                if run.autonomy_mode == AutonomyMode::Confirm {
                    step.status = AgentStepStatus::AwaitingApproval;
                    run.status = AgentRunStatus::AwaitingApproval;
                    run.pending_approval_step_id = Some(step.id.clone());
                    self.sync_step(&session, &mut run, step.clone());
                    self.sync_run(&session, &run);

                    session.broadcast_event(SessionStreamEvent::AgentHud {
                        text: format!("Co-Pilot awaiting approval: {spawn_summary}"),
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
                            action_summary: spawn_summary.clone(),
                            agent_label: run.agent_label.clone(),
                            agent_color: run.agent_color.clone(),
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
                        run.final_summary =
                            Some(format!("Stopped after denial of: {spawn_summary}"));
                        break;
                    }
                    run.status = AgentRunStatus::Running;
                    self.sync_run(&session, &run);
                }

                step.status = AgentStepStatus::Executing;
                self.sync_step(&session, &mut run, step.clone());

                let mut launched = Vec::new();
                let mut spawn_errors = Vec::new();
                for spec in planned {
                    if *abort_rx.borrow() {
                        break;
                    }
                    let child_scope = match Self::constrain_child_scope_to_parent(
                        &session,
                        run.workspace_region,
                        run.target_window.as_ref(),
                        spec.workspace_region,
                        spec.workspace_region_name,
                        spec.target_window,
                    ) {
                        Ok(v) => v,
                        Err(e) => {
                            spawn_errors.push(e);
                            continue;
                        }
                    };
                    let child_steps = spec
                        .max_steps
                        .unwrap_or(run.max_steps)
                        .clamp(1, run.max_steps);
                    match self.start_run(StartAgentRunInput {
                        session_id: session.id.clone(),
                        goal: spec.goal,
                        display_goal: None,
                        provider: Some(run.provider),
                        // Strictly inherit autonomy mode — never escalate Confirm -> Autonomous.
                        autonomy_mode: Some(run.autonomy_mode),
                        max_steps: Some(child_steps),
                        grid_overlay: Some(grid_overlay),
                        parent_run_id: Some(run.run_id.clone()),
                        agent_label: spec.label,
                        agent_color: None,
                        workspace_region: child_scope.workspace_region,
                        workspace_region_name: child_scope.workspace_region_name,
                        target_window: child_scope.target_window,
                        ..Default::default()
                    }) {
                        Ok(child) => {
                            let lbl = child
                                .agent_label
                                .clone()
                                .unwrap_or_else(|| child.run_id.clone());
                            launched.push(format!("{lbl} ({})", child.run_id));
                        }
                        Err(e) => spawn_errors.push(e),
                    }
                }

                if *abort_rx.borrow() {
                    run.status = AgentRunStatus::Stopped;
                    step.status = AgentStepStatus::Denied;
                    step.error = Some("Stopped by user.".into());
                    step.duration_ms = Some(step_started.elapsed().as_millis() as u64);
                    self.sync_step(&session, &mut run, step);
                    break;
                }

                if launched.is_empty() {
                    let err_msg = if spawn_errors.is_empty() {
                        "No co-agents could be spawned.".to_string()
                    } else {
                        spawn_errors.join("; ")
                    };
                    step.status = AgentStepStatus::Error;
                    step.error = Some(err_msg.clone());
                    step.duration_ms = Some(step_started.elapsed().as_millis() as u64);
                    self.sync_step(&session, &mut run, step);
                    history.push(HistoryEntry {
                        step_number: step_num,
                        action_summary: spawn_summary,
                        thought: turn.thought,
                        result: format!("error: {err_msg}"),
                    });
                } else {
                    let mut outcome = format!("Spawned: {}", launched.join(", "));
                    if !spawn_errors.is_empty() {
                        outcome.push_str(&format!(" (skipped: {})", spawn_errors.join("; ")));
                    }
                    step.status = AgentStepStatus::Completed;
                    step.assistant_text = Some(outcome.clone());
                    step.duration_ms = Some(step_started.elapsed().as_millis() as u64);
                    self.sync_step(&session, &mut run, step);
                    history.push(HistoryEntry {
                        step_number: step_num,
                        action_summary: spawn_summary,
                        thought: turn.thought,
                        result: outcome,
                    });
                }

                if step_num == max_steps {
                    run.status = AgentRunStatus::Completed;
                    run.final_summary = Some(format!("Reached max steps ({max_steps})."));
                    break;
                }
                continue;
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
                        let safe_step_action = if has_secret_goal
                            || session.is_action_password_sensitive_for_session(&action)
                        {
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

            // Fail-fast on workspace_region bounds BEFORE prompting a human operator in Confirm mode
            // (matches MCP & session_manager pre-approval checks so operators never approve doomed clicks).
            if let Some(ws_region) = run.workspace_region {
                let (dw, dh) = session.dimensions();
                if let Some(err) = crate::desktop::coop::check_action_workspace_bounds(
                    &action.clamp_to_desktop(dw, dh),
                    ws_region,
                ) {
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
                            run_id: Some(run.run_id.clone()),
                            agent_label: run.agent_label.clone(),
                            agent_color: run.agent_color.clone(),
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
                            run_id: Some(run.run_id.clone()),
                            agent_label: run.agent_label.clone(),
                            agent_color: run.agent_color.clone(),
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
                            run_id: Some(run.run_id.clone()),
                            agent_label: run.agent_label.clone(),
                            agent_color: run.agent_color.clone(),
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
                        agent_label: run.agent_label.clone(),
                        agent_color: run.agent_color.clone(),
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

            // In multi-agent mode, default unspecified typing to direct keystrokes (`TypeMethod::Keys`)
            // so concurrent peers never contend on the shared remote Windows clipboard unless Paste
            // was explicitly requested.
            let is_multi_agent = self.count_live_runs_for_session(&session.id) > 1;
            let force_keys_if_unset = |act: &mut DesktopAction| {
                if !is_multi_agent {
                    return;
                }
                match act {
                    DesktopAction::TypeText { method, .. }
                    | DesktopAction::TypeElement { method, .. }
                        if method.is_none() =>
                    {
                        *method = Some(TypeMethod::Keys);
                    }
                    _ => {}
                }
            };
            let prepared_to_exec = if let Some(mut prepared) = prepared_semantic.take() {
                force_keys_if_unset(&mut prepared.action);
                prepared
            } else {
                force_keys_if_unset(&mut action);
                PreparedSemanticAction {
                    action,
                    target: None,
                }
            };

            let cursor_tag = LeaseCursorTag {
                run_id: run.run_id.clone(),
                agent_label: run
                    .agent_label
                    .clone()
                    .unwrap_or_else(|| "Agent".to_string()),
                agent_color: run
                    .agent_color
                    .clone()
                    .unwrap_or_else(|| agent_color_for_slot(0).to_string()),
            };

            let is_mutating = is_mutating_desktop_action(&prepared_to_exec.action);
            let expects_visual = action_expects_visual_frame(&prepared_to_exec.action);
            let uses_kbd = action_uses_keyboard(&prepared_to_exec.action);
            let mut lease_guard = if is_mutating {
                match session
                    .coop()
                    .acquire_lease(
                        LeaseAcquireRequest::for_agent(
                            &run.run_id,
                            &cursor_tag.agent_label,
                            &cursor_tag.agent_color,
                            &action_label,
                        ),
                        Some(abort_rx.clone()),
                        Some(session.lease_broadcast_fn()),
                    )
                    .await
                {
                    Ok(g) => Some(g),
                    Err(_) => {
                        run.status = AgentRunStatus::Stopped;
                        step.status = AgentStepStatus::Denied;
                        step.error = Some("Stopped by user.".into());
                        step.duration_ms = Some(step_started.elapsed().as_millis() as u64);
                        self.sync_step(&session, &mut run, step);
                        break;
                    }
                }
            } else {
                None
            };

            // Pre-execution optimistic freshness gate (evaluated INSIDE `input_lease`, including
            // post-approval in `Confirm` mode, BEFORE arming `modifier_cleanup_fn` so stale
            // keyboard actions release the lease with zero synthetic key-ups).
            if is_mutating && step_stale_retries < MAX_STALE_RETRIES_PER_STEP {
                let cur_epoch = session.input_epoch();
                let cur_frame = session.latest_rgba_frame();
                let (cur_dw, cur_dh) = session.dimensions();
                if let FreshnessVerdict::Stale { reason } = evaluate_freshness(
                    obs_stamp,
                    cur_epoch,
                    cur_frame,
                    cur_dw,
                    cur_dh,
                    &prepared_to_exec.action,
                )
                .await
                {
                    drop(lease_guard);
                    step_stale_retries += 1;
                    retry_same_step = true;
                    run.stale_retries = run.stale_retries.saturating_add(1);
                    step.status = AgentStepStatus::StaleRetried;
                    step.error = Some(reason);
                    step.duration_ms = Some(step_started.elapsed().as_millis() as u64);
                    self.sync_step(&session, &mut run, step);
                    self.sync_run(&session, &run);
                    continue;
                }
                if *abort_rx.borrow() {
                    drop(lease_guard);
                    run.status = AgentRunStatus::Stopped;
                    step.status = AgentStepStatus::Denied;
                    step.error = Some("Stopped by user.".into());
                    step.duration_ms = Some(step_started.elapsed().as_millis() as u64);
                    self.sync_step(&session, &mut run, step);
                    break;
                }
            }

            if uses_kbd && let Some(ref mut g) = lease_guard {
                g.set_modifier_cleanup(session.modifier_cleanup_fn());
            }

            let mut settle_rx = session.subscribe_frames();
            let is_pwd = has_secret_goal
                || session.is_action_password_sensitive_for_session(&prepared_to_exec.action);
            let exec_res = session
                .execute_prepared_semantic_action_under_lease(
                    prepared_to_exec,
                    ActionSource::Agent,
                    is_pwd,
                    run.autonomy_mode == AutonomyMode::Confirm,
                    Some(&cursor_tag),
                    run.workspace_region,
                    run.target_window.as_ref().map(|tw| tw.hwnd),
                    (lease_guard.is_some() && expects_visual).then_some(&mut settle_rx),
                )
                .await;
            if let Ok((_, _, Some(commit_pre_seq))) = &exec_res
                && lease_guard.is_some()
            {
                session
                    .wait_for_post_action_frame_settle(
                        *commit_pre_seq,
                        &mut settle_rx,
                        Some(abort_rx.clone()),
                    )
                    .await;
            }
            drop(lease_guard);
            let exec_res = exec_res.map(|(lbl, _, _)| lbl);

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
        cleanup_guard.release_auto_mode_once();
        self.finish_run(&session, &mut run);
        cleanup_guard.finished = true;
    }

    fn finish_run(&self, session: &DesktopSession, run: &mut AgentRunState) {
        {
            // Mark terminal in `active_runs` first so concurrent `increment_run_tool_calls`
            // snapshots carry the terminal status and never regress the thread message.
            let mut active_guard = self.active_runs.lock().unwrap();
            if let Some(current) = active_guard.get_mut(&run.run_id) {
                run.tool_call_count = run.tool_call_count.max(current.tool_call_count);
                current.status = run.status;
                current.ended_at = run.ended_at.clone();
            }
        }
        // Record in history BEFORE removing from active_runs so concurrent `get_run_by_id`
        // lookups (e.g. Fleet dispatcher polling) never observe a transient disappearance gap.
        self.push_history_stripped(run);
        {
            let mut active_guard = self.active_runs.lock().unwrap();
            if let Some(removed) = active_guard.remove(&run.run_id)
                && removed.tool_call_count > run.tool_call_count
            {
                run.tool_call_count = removed.tool_call_count;
                let mut hist = self.history.lock().unwrap();
                if let Some(h) = hist.iter_mut().find(|h| h.run_id == run.run_id) {
                    h.tool_call_count = run.tool_call_count;
                }
            }
            let mut grants = self.harness_mcp_grants.lock().unwrap();
            grants.remove(&run.run_id);
            let mut abort_guard = self.abort_txs.lock().unwrap();
            abort_guard.remove(&run.run_id);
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
        if let Some(ref tid) = run.thread_id {
            THREAD_STORE.upsert_assistant_message_for_run(tid, run, false);
            Self::schedule_thread_store_persist();
        }
        if session.coop().release_claims_for_run(&run.run_id) > 0 {
            session.broadcast_coop_board_update();
        }
        self.bump_revision();
        session.broadcast_event(SessionStreamEvent::AgentRunUpdate { run: run.clone() });
    }
}

struct RunCleanupGuard {
    session: Arc<DesktopSession>,
    acquired_auto_mode: bool,
    run_id: String,
    finished: bool,
}

impl RunCleanupGuard {
    fn release_auto_mode_once(&mut self) {
        if self.acquired_auto_mode {
            self.acquired_auto_mode = false;
            self.session.leave_autonomous_control_mode();
        }
    }
}

impl Drop for RunCleanupGuard {
    fn drop(&mut self) {
        self.release_auto_mode_once();
        if self.session.coop().release_claims_for_run(&self.run_id) > 0 {
            self.session.broadcast_coop_board_update();
        }
        if self.finished {
            return;
        }
        let mut snapshot_to_emit = None;
        if let Ok(mut active_guard) = AGENT_RUNNER.active_runs.lock() {
            if let Ok(mut grants) = AGENT_RUNNER.harness_mcp_grants.lock() {
                grants.remove(&self.run_id);
            }
            if let Ok(mut abort_guard) = AGENT_RUNNER.abort_txs.lock() {
                abort_guard.remove(&self.run_id);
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
            if let Some(run) = active_guard.get_mut(&self.run_id) {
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
            if let Ok(mut active_guard) = AGENT_RUNNER.active_runs.lock() {
                active_guard.remove(&self.run_id);
            }
            if let Some(ref tid) = snapshot.thread_id {
                THREAD_STORE.upsert_assistant_message_for_run(tid, &snapshot, false);
                AgentRunner::schedule_thread_store_persist();
            }
            AGENT_RUNNER.bump_revision();
            self.session
                .broadcast_event(SessionStreamEvent::AgentRunUpdate { run: snapshot });
        } else if let Ok(mut active_guard) = AGENT_RUNNER.active_runs.lock()
            && active_guard.remove(&self.run_id).is_some()
        {
            AGENT_RUNNER.bump_revision();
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::config::SANDBOX_HOST_ID;
    use crate::types::ControlMode;

    #[test]
    fn spawn_agents_denial_reason_enforces_depth1_and_secret_policies() {
        assert!(AgentRunner::spawn_agents_denial_reason(None, false).is_none());
        assert!(
            AgentRunner::spawn_agents_denial_reason(Some("run-lead"), false)
                .unwrap()
                .contains("depth is 1")
        );
        assert!(
            AgentRunner::spawn_agents_denial_reason(None, true)
                .unwrap()
                .contains("secret parameters")
        );
    }

    #[tokio::test]
    async fn run_cleanup_guard_drop_restores_refcounted_mode_and_clears_active_state() {
        let sess = SESSION_MANAGER
            .create_session(SANDBOX_HOST_ID, None, None)
            .expect("sandbox session");
        let sid = sess.id.clone();
        let run_id = format!("run-guard-{}", &uuid::Uuid::new_v4().to_string()[..8]);
        let step_id = format!("step-guard-{}", &uuid::Uuid::new_v4().to_string()[..8]);

        // Enter autonomous mode and seed an in-flight run + pending approval
        sess.enter_autonomous_control_mode();
        assert_eq!(sess.get_info().control_mode, ControlMode::Autonomous);

        let (approval_tx, approval_rx) = oneshot::channel();
        {
            let mut active = AGENT_RUNNER.active_runs.lock().unwrap();
            active.insert(
                run_id.clone(),
                AgentRunState {
                    run_id: run_id.clone(),
                    session_id: sid.clone(),
                    goal: "Simulated panic run".into(),
                    provider: ProviderId::Anthropic,
                    model: "claude".into(),
                    autonomy_mode: AutonomyMode::Autonomous,
                    max_steps: 3,
                    status: AgentRunStatus::Running,
                    started_at: Utc::now().to_rfc3339(),
                    ended_at: None,
                    final_summary: None,
                    error: None,
                    steps: Vec::new(),
                    pending_approval_step_id: Some(step_id.clone()),
                    parent_run_id: None,
                    agent_label: Some("Panic Worker".into()),
                    agent_color: Some("#22c55e".into()),
                    workspace_region: None,
                    workspace_region_name: None,
                    target_window: None,
                    stale_retries: 0,
                    thread_id: None,
                    user_message_id: None,
                    assistant_message_id: None,
                    reply_to_message_id: None,
                    tool_call_count: 0,
                },
            );
            AGENT_RUNNER.pending_approvals.lock().unwrap().insert(
                step_id.clone(),
                PendingAgentApproval {
                    session_id: sid.clone(),
                    host_id: sess.host.id.clone(),
                    host_name: sess.host.name.clone(),
                    run_id: run_id.clone(),
                    label: "Step 1".into(),
                    action_summary: "Click".into(),
                    agent_label: Some("Panic Worker".into()),
                    agent_color: Some("#22c55e".into()),
                    timestamp: Utc::now().to_rfc3339(),
                    tx: approval_tx,
                },
            );
        }

        // Simulate unwind by dropping `RunCleanupGuard` with `finished == false`
        {
            let _guard = RunCleanupGuard {
                session: sess.clone(),
                acquired_auto_mode: true,
                run_id: run_id.clone(),
                finished: false,
            };
        }

        assert_eq!(
            sess.get_info().control_mode,
            ControlMode::Human,
            "RunCleanupGuard::drop must restore ControlMode::Human when last autonomous run unwinds"
        );
        assert!(
            AGENT_RUNNER
                .list_active_runs_for_session(&sid)
                .iter()
                .all(|r| r.run_id != run_id),
            "unwound run must be removed from active_runs"
        );
        assert_eq!(
            approval_rx.await,
            Ok(false),
            "pending Co-Pilot approval must be denied cleanly on unwind"
        );
        let hist = AGENT_RUNNER
            .get_run_by_id(&run_id)
            .expect("unwound run recorded in history");
        assert_eq!(hist.status, AgentRunStatus::Error);

        // Verify double-release protection when `release_auto_mode_once` already ran before drop
        sess.enter_autonomous_control_mode();
        sess.enter_autonomous_control_mode();
        {
            let mut g = RunCleanupGuard {
                session: sess.clone(),
                acquired_auto_mode: true,
                run_id: "run-no-double-release".into(),
                finished: false,
            };
            g.release_auto_mode_once();
            // Dropping `g` now must NOT decrement the peer's refcount a second time!
        }
        assert_eq!(
            sess.get_info().control_mode,
            ControlMode::Autonomous,
            "dropping guard after release_auto_mode_once must NOT decrement peer's refcount"
        );
        sess.leave_autonomous_control_mode();
        assert_eq!(sess.get_info().control_mode, ControlMode::Human);

        SESSION_MANAGER.delete_session(&sid);
    }
}
