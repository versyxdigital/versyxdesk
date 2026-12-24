//! Per-session cooperative multi-agent input lease, epoch tracking, and coordination state.
//!
//! Design invariants:
//! - Fair FIFO input serialization via `tokio::sync::Mutex<()>` so multiple agents on the same
//!   `DesktopSession` can run LLM inference concurrently while never trampling each other's
//!   cursor, keyboard focus, modifier keys, or clipboard.
//! - Zero lock-holding across LLM calls or human Co-Pilot approval waits.
//! - Strict human preemption: live human mouse/keyboard events bump `input_epoch` and establish
//!   a short polite yield window (`HUMAN_INPUT_YIELD_MS`) so queued agents never snatch the cursor
//!   from an actively steering human operator.
//! - Ref-counted `ControlMode::Autonomous` transitions so concurrent autonomous runs on a session
//!   restore the operator's prior mode ONLY when the last autonomous run exits.

use crate::desktop::visual_diff::{
    FrameDiffOptions, FrameSample, compare_frame_samples, extract_region_sample_from_rgba,
};
use crate::types::{
    ActiveInputLease, ControlMode, CoopBoardEntry, CoopBoardKind, CoopClaimInfo, DesktopAction,
    LeaseWaiterInfo, RgbaFrame, ScreenRegion, SessionCoopBoardSnapshot, SessionCoopSnapshot,
    SessionLeaseSnapshot,
};
use chrono::Utc;
use std::sync::atomic::{AtomicI32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{Notify, OwnedMutexGuard, watch};

/// Default per-session cooperative agent limit (configurable `1..=8` in `AgentDefaultsConfig`).
pub const DEFAULT_MAX_AGENTS_PER_SESSION: u32 = 4;
/// Hard upper bound for configurable `agent.maxAgentsPerSession`.
pub const MAX_AGENTS_PER_SESSION_HARD_CAP: u32 = 8;
/// Global hard ceiling across all simultaneously open remote sessions.
pub const MAX_TOTAL_ACTIVE_AGENT_RUNS: usize = 24;
/// Polite yield window (ms) after live human mouse/keyboard input before a queued agent injects.
pub const HUMAN_INPUT_YIELD_MS: u64 = 600;
/// Maximum bounded wait (ms) before taking a turn screenshot while a peer holds `input_lease`.
pub const PRE_OBSERVE_LEASE_WAIT_MS: u64 = 1_500;
/// Maximum bounded wait (ms) inside `input_lease` after mutating input for `RgbaFrame.seq` to advance.
pub const POST_ACTION_FRAME_SETTLE_MS: u64 = 280;
/// Maximum free stale-frame retries per step before proceeding (prevents infinite livelock under
/// continuous background animation while protecting agents from burning `max_steps` on peer churn).
pub const MAX_STALE_RETRIES_PER_STEP: u32 = 2;
/// Maximum UTF-8 characters for a sanitized agent display label.
pub const MAX_AGENT_LABEL_CHARS: usize = 40;
/// Maximum UTF-8 characters for a lease action summary.
const MAX_LEASE_SUMMARY_CHARS: usize = 120;
/// Maximum retained notes on a session's ephemeral Shared Coordination Board.
pub const MAX_COOP_NOTES: usize = 24;
/// Maximum simultaneous active target claims on a session's Shared Coordination Board.
pub const MAX_COOP_CLAIMS: usize = 16;
/// Maximum recent peer action summaries retained on the Shared Coordination Board.
pub const MAX_PEER_ACTIONS: usize = 12;
/// Maximum UTF-8 characters per coordination board note or peer action summary.
pub const MAX_COOP_ENTRY_CHARS: usize = 240;
/// Maximum UTF-8 characters for a coordination board claim target key.
pub const MAX_COOP_CLAIM_TARGET_CHARS: usize = 80;

/// Curated 8-color high-contrast palette for multi-agent viewport reticles & roster badges.
pub const AGENT_COLOR_PALETTE: [&str; 8] = [
    "#22c55e", // Emerald (Agent 1)
    "#38bdf8", // Sky (Agent 2)
    "#f59e0b", // Amber (Agent 3)
    "#a78bfa", // Violet (Agent 4)
    "#fb7185", // Rose (Agent 5)
    "#22d3ee", // Cyan (Agent 6)
    "#a3e635", // Lime (Agent 7)
    "#fb923c", // Orange (Agent 8)
];

pub fn agent_color_for_slot(slot: usize) -> &'static str {
    AGENT_COLOR_PALETTE[slot % AGENT_COLOR_PALETTE.len()]
}

/// Stable deterministic accent color for external MCP subagents identified by `agentLabel`.
pub fn agent_color_for_label(label: &str) -> &'static str {
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in label.as_bytes() {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    AGENT_COLOR_PALETTE[(hash as usize) % AGENT_COLOR_PALETTE.len()]
}

/// Strips Unicode bidi/format/tag characters, collapses control characters/newlines/whitespace
/// into single spaces, and caps length for safe single-line UI, HUD, and LLM prompt injection
/// boundaries.
pub fn sanitize_single_line_text(raw: &str, max_chars: usize) -> String {
    let mut out = String::new();
    let mut count = 0usize;
    for ch in raw.chars() {
        if count >= max_chars {
            break;
        }
        if matches!(
            ch,
            '\u{061C}'
                | '\u{200E}'
                | '\u{200F}'
                | '\u{202A}'..='\u{202E}'
                | '\u{2066}'..='\u{2069}'
                | '\u{FEFF}'
                | '\u{E0000}'..='\u{E007F}'
        ) {
            continue;
        }
        if ch.is_control() || matches!(ch, '\u{2028}' | '\u{2029}') {
            if !out.is_empty() && !out.ends_with(' ') {
                out.push(' ');
                count += 1;
            }
            continue;
        }
        if ch.is_whitespace() {
            if !out.is_empty() && !out.ends_with(' ') {
                out.push(' ');
                count += 1;
            }
            continue;
        }
        out.push(ch);
        count += 1;
    }
    out.trim_end().to_string()
}

/// Strips control/bidi/tag characters, collapses whitespace, and caps length for safe UI/HUD display.
pub fn sanitize_agent_label(raw: &str) -> String {
    sanitize_single_line_text(raw, MAX_AGENT_LABEL_CHARS)
}

/// Validates and normalizes an optional `#RRGGBB` accent hex color string.
pub fn sanitize_agent_color(raw: &str) -> Option<String> {
    let s = raw.trim();
    if s.len() == 7 && s.starts_with('#') && s[1..].bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(s.to_ascii_lowercase())
    } else {
        None
    }
}

fn sanitize_summary(raw: &str) -> String {
    sanitize_single_line_text(raw, MAX_LEASE_SUMMARY_CHARS)
}

/// Metadata identifying who is acquiring or waiting for a session's Cooperative Input Lease.
#[derive(Debug, Clone)]
pub struct LeaseAcquireRequest {
    pub holder_id: String,
    pub agent_label: String,
    pub agent_color: String,
    pub action_summary: String,
}

impl LeaseAcquireRequest {
    pub fn for_agent(
        run_id: impl Into<String>,
        agent_label: impl Into<String>,
        agent_color: impl Into<String>,
        action_summary: impl Into<String>,
    ) -> Self {
        let lbl = sanitize_agent_label(&agent_label.into());
        let col = sanitize_agent_color(&agent_color.into())
            .unwrap_or_else(|| AGENT_COLOR_PALETTE[0].to_string());
        Self {
            holder_id: run_id.into(),
            agent_label: if lbl.is_empty() { "Agent".into() } else { lbl },
            agent_color: col,
            action_summary: sanitize_summary(&action_summary.into()),
        }
    }

    pub fn for_source(
        holder_id: impl Into<String>,
        label: impl Into<String>,
        action_summary: impl Into<String>,
    ) -> Self {
        Self::for_agent(holder_id, label, AGENT_COLOR_PALETTE[1], action_summary)
    }
}

/// Tag forwarded alongside desktop actions so `SessionStreamEvent::AgentCursor` renders with
/// the owning agent's identity and distinct accent color.
#[derive(Debug, Clone)]
pub struct LeaseCursorTag {
    pub run_id: String,
    pub agent_label: String,
    pub agent_color: String,
}

struct LeaseTrackerState {
    active: Option<ActiveInputLease>,
    waiters: Vec<(u64, LeaseWaiterInfo)>,
    next_ticket: u64,
}

/// Ref-counted tracker for `ControlMode::Human -> Autonomous` transitions.
/// Stored inside `SessionMutableState` so control-mode inspection, refcount mutation, and
/// `st.control_mode` updates happen atomically under a single lock with zero cross-lock TOCTOU.
#[derive(Debug, Default)]
pub struct AutoModeTracker {
    active_count: usize,
    saved_prev_mode: Option<ControlMode>,
}

impl AutoModeTracker {
    /// Records an autonomous agent entering the session. Returns `true` when the caller should
    /// transition `control_mode` from `Human` to `Autonomous`.
    pub fn acquire(&mut self, current_mode: ControlMode) -> bool {
        self.active_count += 1;
        if self.active_count == 1 && current_mode == ControlMode::Human {
            self.saved_prev_mode = Some(current_mode);
            true
        } else {
            false
        }
    }

    /// Records an autonomous agent exiting the session. Returns `Some(prev_mode)` ONLY when the
    /// last autonomous agent exits AND the session is still in `ControlMode::Autonomous` (never
    /// overriding a manual operator switch to `Human` / `Copilot` / `Watch`).
    pub fn release(&mut self, current_mode: ControlMode) -> Option<ControlMode> {
        self.active_count = self.active_count.saturating_sub(1);
        if self.active_count == 0 {
            let prev = self.saved_prev_mode.take();
            if current_mode == ControlMode::Autonomous {
                return prev;
            }
        }
        None
    }
}

/// Escapes XML metacharacters (`&`, `<`, `>`, `"`, `'`) before injecting peer/board text into
/// delimited prompt sections like `<peer_coordination_board>`.
pub fn xml_escape(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            other => out.push(other),
        }
    }
    out
}

#[derive(Debug, Default)]
struct SessionCoopBoard {
    notes: Vec<CoopBoardEntry>,
    claims: Vec<CoopClaimInfo>,
    recent_peer_actions: Vec<String>,
    next_note_seq: u64,
}

/// Callback invoked whenever a lease is acquired or released so the owning `DesktopSession`
/// can broadcast `SessionStreamEvent::AgentLeaseUpdate` without creating circular imports.
pub type LeaseBroadcastFn = Arc<dyn Fn(SessionLeaseSnapshot) + Send + Sync>;

/// Per-session cooperative coordination engine owned by `DesktopSession`.
pub struct SessionCoopState {
    input_lease: Arc<tokio::sync::Mutex<()>>,
    lease_idle_notify: Notify,
    input_epoch: AtomicU64,
    human_input_epoch: AtomicU64,
    /// Tracks the previous human mouse button mask so passive hover (`0 -> 0`) never spuriously
    /// bumps `input_epoch` at 60 Hz, while press (`0 -> m`), drag (`m -> m`), and release (`m -> 0`)
    /// all immediately trigger human preemption and freshness invalidation.
    last_human_mouse_mask: AtomicI32,
    /// Monotonic anchor for `human_yield_until_ms` (immune to NTP / wall-clock jumps).
    monotonic_origin: Instant,
    /// Elapsed milliseconds since `monotonic_origin` until which queued agents politely yield
    /// (`0` = no active yield window).
    human_yield_until_ms: AtomicU64,
    revision: AtomicU64,
    tracker: Mutex<LeaseTrackerState>,
    /// Separate lock from `tracker` (never nested) holding ephemeral notes, claims, and peer log.
    board: Mutex<SessionCoopBoard>,
}

impl Default for SessionCoopState {
    fn default() -> Self {
        Self::new()
    }
}

impl SessionCoopState {
    pub fn new() -> Self {
        Self {
            input_lease: Arc::new(tokio::sync::Mutex::new(())),
            lease_idle_notify: Notify::new(),
            input_epoch: AtomicU64::new(1),
            human_input_epoch: AtomicU64::new(0),
            last_human_mouse_mask: AtomicI32::new(0),
            monotonic_origin: Instant::now(),
            human_yield_until_ms: AtomicU64::new(0),
            revision: AtomicU64::new(1),
            tracker: Mutex::new(LeaseTrackerState {
                active: None,
                waiters: Vec::new(),
                next_ticket: 1,
            }),
            board: Mutex::new(SessionCoopBoard::default()),
        }
    }

    pub fn input_epoch(&self) -> u64 {
        self.input_epoch.load(Ordering::Acquire)
    }

    pub fn human_input_epoch(&self) -> u64 {
        self.human_input_epoch.load(Ordering::Acquire)
    }

    pub fn bump_input_epoch(&self) -> u64 {
        let next = self.input_epoch.fetch_add(1, Ordering::AcqRel) + 1;
        self.bump_revision();
        next
    }

    fn monotonic_now_ms(&self) -> u64 {
        self.monotonic_origin
            .elapsed()
            .as_millis()
            .min(u64::MAX as u128) as u64
    }

    /// Lock-free recording of live human mouse/keyboard activity so queued agents politely yield
    /// and subsequent freshness checks detect human intervention immediately.
    pub fn record_human_input(&self) {
        let now_ms = self.monotonic_now_ms();
        self.input_epoch.fetch_add(1, Ordering::AcqRel);
        self.human_input_epoch.fetch_add(1, Ordering::AcqRel);
        self.human_yield_until_ms.fetch_max(
            now_ms.saturating_add(HUMAN_INPUT_YIELD_MS).max(1),
            Ordering::Release,
        );
        self.bump_revision();
    }

    /// Records a live human mouse event, bumping `input_epoch` and the human yield window ONLY
    /// on active button press, drag, or release (`mask != 0 || prev_mask != 0`). Passive hover
    /// (`mask == 0 && prev_mask == 0`) does NOT bump `input_epoch` so moving the cursor across
    /// the viewport to click **Approve** never causes 60 Hz false staleness.
    pub fn record_human_mouse(&self, mask: i32) {
        let prev = self.last_human_mouse_mask.swap(mask, Ordering::AcqRel);
        if mask != 0 || prev != 0 {
            self.record_human_input();
        }
    }

    pub fn human_yield_remaining(&self) -> Option<Duration> {
        let until = self.human_yield_until_ms.load(Ordering::Acquire);
        if until == 0 {
            return None;
        }
        let now = self.monotonic_now_ms();
        if until > now {
            let rem = (until - now).min(HUMAN_INPUT_YIELD_MS);
            Some(Duration::from_millis(rem))
        } else {
            None
        }
    }

    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }

    fn bump_revision(&self) {
        self.revision.fetch_add(1, Ordering::Release);
    }

    pub fn is_lease_active(&self) -> bool {
        self.tracker
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .active
            .is_some()
    }

    /// Pre-observation barrier: if a peer currently holds `input_lease`, waits cleanly (bounded
    /// and abort-aware) until that peer's action + post-action frame settle complete so this
    /// agent never captures a half-finished stroke or mid-typing frame. Zero wait when idle.
    pub async fn wait_for_idle_before_observe(
        &self,
        mut abort_rx: Option<watch::Receiver<bool>>,
        max_wait: Duration,
    ) {
        if !self.is_lease_active() || max_wait.is_zero() {
            return;
        }
        let deadline = tokio::time::Instant::now() + max_wait;
        loop {
            if let Some(ref rx) = abort_rx
                && *rx.borrow()
            {
                return;
            }
            // Register waiter BEFORE checking `is_lease_active()` so we cannot miss a wakeup
            // fired concurrently on lease drop.
            let notified = self.lease_idle_notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if !self.is_lease_active() {
                return;
            }
            match abort_rx.as_mut() {
                Some(rx) => {
                    tokio::select! {
                        biased;
                        _ = wait_abort(rx) => return,
                        _ = tokio::time::sleep_until(deadline) => return,
                        _ = notified => {}
                    }
                }
                None => {
                    tokio::select! {
                        biased;
                        _ = tokio::time::sleep_until(deadline) => return,
                        _ = notified => {}
                    }
                }
            }
        }
    }

    pub fn snapshot(&self) -> SessionLeaseSnapshot {
        let tr = self.tracker.lock().unwrap_or_else(|e| e.into_inner());
        SessionLeaseSnapshot {
            input_epoch: self.input_epoch.load(Ordering::Acquire),
            active: tr.active.clone(),
            waiters: tr.waiters.iter().map(|(_, w)| w.clone()).collect(),
        }
    }

    /// Returns a cloned snapshot of this session's ephemeral Shared Coordination Board.
    pub fn board_snapshot(&self) -> SessionCoopBoardSnapshot {
        let board = self.board.lock().unwrap_or_else(|e| e.into_inner());
        SessionCoopBoardSnapshot {
            notes: board.notes.clone(),
            claims: board.claims.clone(),
            recent_peer_actions: board.recent_peer_actions.clone(),
        }
    }

    /// Returns the combined lease + board cooperative snapshot for REST, MCP, and GPUI consumers.
    pub fn full_snapshot(&self) -> SessionCoopSnapshot {
        SessionCoopSnapshot {
            input_epoch: self.input_epoch(),
            revision: self.revision(),
            lease: self.snapshot(),
            board: self.board_snapshot(),
        }
    }

    /// Posts a bounded sanitized note onto the ephemeral Shared Coordination Board (`MAX_COOP_NOTES = 24`).
    pub fn post_board_note(
        &self,
        run_id: Option<&str>,
        author_label: &str,
        author_color: &str,
        kind: CoopBoardKind,
        target: Option<&str>,
        message: &str,
    ) -> Result<CoopBoardEntry, String> {
        let clean_msg = sanitize_single_line_text(message, MAX_COOP_ENTRY_CHARS);
        if clean_msg.is_empty() {
            return Err("Coordination board note cannot be empty.".into());
        }
        let clean_author = {
            let lbl = sanitize_agent_label(author_label);
            if lbl.is_empty() {
                if kind == CoopBoardKind::Operator {
                    "Operator".to_string()
                } else {
                    "Agent".to_string()
                }
            } else {
                lbl
            }
        };
        let clean_color = sanitize_agent_color(author_color)
            .unwrap_or_else(|| agent_color_for_label(&clean_author).to_string());
        let clean_target = target
            .map(|t| sanitize_single_line_text(t, MAX_COOP_CLAIM_TARGET_CHARS))
            .filter(|t| !t.is_empty());

        let entry = {
            let mut board = self.board.lock().unwrap_or_else(|e| e.into_inner());
            board.next_note_seq = board.next_note_seq.saturating_add(1);
            let e = CoopBoardEntry {
                id: format!("note-{}", board.next_note_seq),
                run_id: run_id.map(str::to_string),
                author_label: clean_author,
                author_color: clean_color,
                kind,
                target: clean_target,
                message: clean_msg,
                timestamp: Utc::now().to_rfc3339(),
            };
            board.notes.push(e.clone());
            if board.notes.len() > MAX_COOP_NOTES {
                let drop_n = board.notes.len() - MAX_COOP_NOTES;
                board.notes.drain(..drop_n);
            }
            e
        };
        self.bump_revision();
        Ok(entry)
    }

    /// Claims a named work target (e.g., `"billing-section"`, `"PowerShell"`, `"top-left"`) on
    /// the session's Shared Coordination Board (`MAX_COOP_CLAIMS = 16`). Fails cleanly if another
    /// live agent already owns the same target key (case-insensitive).
    pub fn claim_board_target(
        &self,
        run_id: &str,
        agent_label: &str,
        agent_color: &str,
        target_key: &str,
        region: Option<ScreenRegion>,
        note: Option<&str>,
    ) -> Result<CoopClaimInfo, String> {
        let clean_target = sanitize_single_line_text(target_key, MAX_COOP_CLAIM_TARGET_CHARS);
        if clean_target.is_empty() {
            return Err("Claim target cannot be empty.".into());
        }
        let clean_run_id = sanitize_single_line_text(run_id, 64);
        if clean_run_id.is_empty() {
            return Err("Claim owner id cannot be empty.".into());
        }
        let clean_author = {
            let lbl = sanitize_agent_label(agent_label);
            if lbl.is_empty() { "Agent".to_string() } else { lbl }
        };
        let clean_color = sanitize_agent_color(agent_color)
            .unwrap_or_else(|| agent_color_for_label(&clean_author).to_string());
        let clean_note = note
            .map(|m| sanitize_single_line_text(m, MAX_COOP_ENTRY_CHARS))
            .filter(|m| !m.is_empty());

        let claim = {
            let mut board = self.board.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(existing) = board
                .claims
                .iter_mut()
                .find(|c| c.target_key.eq_ignore_ascii_case(&clean_target))
            {
                if existing.run_id != clean_run_id {
                    return Err(format!(
                        "Target \"{}\" is already claimed by {}.",
                        existing.target_key, existing.agent_label
                    ));
                }
                existing.agent_label = clean_author.clone();
                existing.agent_color = clean_color.clone();
                if region.is_some() {
                    existing.region = region;
                }
                existing.claimed_at = Utc::now().to_rfc3339();
                let updated = existing.clone();
                if let Some(msg) = clean_note {
                    board.next_note_seq = board.next_note_seq.saturating_add(1);
                    let note_id = format!("note-{}", board.next_note_seq);
                    board.notes.push(CoopBoardEntry {
                        id: note_id,
                        run_id: Some(clean_run_id),
                        author_label: clean_author,
                        author_color: clean_color,
                        kind: CoopBoardKind::Claim,
                        target: Some(clean_target),
                        message: msg,
                        timestamp: Utc::now().to_rfc3339(),
                    });
                    if board.notes.len() > MAX_COOP_NOTES {
                        let drop_n = board.notes.len() - MAX_COOP_NOTES;
                        board.notes.drain(..drop_n);
                    }
                }
                updated
            } else {
                if board.claims.len() >= MAX_COOP_CLAIMS {
                    return Err(format!(
                        "Coordination board claim limit reached ({MAX_COOP_CLAIMS} active claims)."
                    ));
                }
                let created = CoopClaimInfo {
                    target_key: clean_target.clone(),
                    run_id: clean_run_id.clone(),
                    agent_label: clean_author.clone(),
                    agent_color: clean_color.clone(),
                    region,
                    claimed_at: Utc::now().to_rfc3339(),
                };
                board.claims.push(created.clone());
                board.next_note_seq = board.next_note_seq.saturating_add(1);
                let note_id = format!("note-{}", board.next_note_seq);
                let msg = clean_note.unwrap_or_else(|| format!("Claimed \"{clean_target}\""));
                board.notes.push(CoopBoardEntry {
                    id: note_id,
                    run_id: Some(clean_run_id),
                    author_label: clean_author,
                    author_color: clean_color,
                    kind: CoopBoardKind::Claim,
                    target: Some(clean_target),
                    message: msg,
                    timestamp: Utc::now().to_rfc3339(),
                });
                if board.notes.len() > MAX_COOP_NOTES {
                    let drop_n = board.notes.len() - MAX_COOP_NOTES;
                    board.notes.drain(..drop_n);
                }
                created
            }
        };
        self.bump_revision();
        Ok(claim)
    }

    /// Marks a claimed target as done and releases it (when `owner_run_id` is `Some(id)`, only
    /// releases claims owned by that `id` so one peer cannot silently revoke another peer's lock).
    pub fn complete_board_claim(
        &self,
        owner_run_id: Option<&str>,
        author_label: &str,
        author_color: &str,
        target_key: &str,
        note: Option<&str>,
    ) -> Result<bool, String> {
        let clean_target = sanitize_single_line_text(target_key, MAX_COOP_CLAIM_TARGET_CHARS);
        if clean_target.is_empty() {
            return Err("Target key cannot be empty for \"done\".".into());
        }
        let clean_author = {
            let lbl = sanitize_agent_label(author_label);
            if lbl.is_empty() { "Agent".to_string() } else { lbl }
        };
        let clean_color = sanitize_agent_color(author_color)
            .unwrap_or_else(|| agent_color_for_label(&clean_author).to_string());
        let clean_note = note
            .map(|m| sanitize_single_line_text(m, MAX_COOP_ENTRY_CHARS))
            .filter(|m| !m.is_empty())
            .unwrap_or_else(|| format!("Completed \"{clean_target}\""));

        let clean_owner_id = owner_run_id
            .map(|id| sanitize_single_line_text(id, 64))
            .filter(|id| !id.is_empty());
        if owner_run_id.is_some() && clean_owner_id.is_none() {
            return Err("Claim owner id cannot be empty.".into());
        }
        let released = {
            let mut board = self.board.lock().unwrap_or_else(|e| e.into_inner());
            let mut did_release = false;
            if let Some(pos) = board
                .claims
                .iter()
                .position(|c| c.target_key.eq_ignore_ascii_case(&clean_target))
            {
                if let Some(ref expected_owner) = clean_owner_id
                    && board.claims[pos].run_id != *expected_owner
                {
                    return Err(format!(
                        "Target \"{}\" is currently claimed by {}; only its owner can mark it done.",
                        board.claims[pos].target_key, board.claims[pos].agent_label
                    ));
                }
                board.claims.remove(pos);
                did_release = true;
            }
            board.next_note_seq = board.next_note_seq.saturating_add(1);
            let note_id = format!("note-{}", board.next_note_seq);
            board.notes.push(CoopBoardEntry {
                id: note_id,
                run_id: clean_owner_id,
                author_label: clean_author,
                author_color: clean_color,
                kind: CoopBoardKind::Done,
                target: Some(clean_target),
                message: clean_note,
                timestamp: Utc::now().to_rfc3339(),
            });
            if board.notes.len() > MAX_COOP_NOTES {
                let drop_n = board.notes.len() - MAX_COOP_NOTES;
                board.notes.drain(..drop_n);
            }
            did_release
        };
        self.bump_revision();
        Ok(released)
    }

    /// Automatically releases all claims owned by `run_id` when that agent exits or is stopped.
    pub fn release_claims_for_run(&self, run_id: &str) -> usize {
        let clean_run_id = sanitize_single_line_text(run_id, 64);
        if clean_run_id.is_empty() {
            return 0;
        }
        let removed = {
            let mut board = self.board.lock().unwrap_or_else(|e| e.into_inner());
            let before = board.claims.len();
            board.claims.retain(|c| c.run_id != clean_run_id);
            before.saturating_sub(board.claims.len())
        };
        if removed > 0 {
            self.bump_revision();
        }
        removed
    }

    /// Records a bounded single-line summary of a completed peer action (`MAX_PEER_ACTIONS = 12`).
    /// When `redact` is `true`, replaces the raw payload with a fixed non-sensitive label.
    pub fn record_peer_action(&self, agent_label: &str, summary: &str, redact: bool) {
        let clean_author = {
            let lbl = sanitize_agent_label(agent_label);
            if lbl.is_empty() { "Agent".to_string() } else { lbl }
        };
        let clean_summary = if redact {
            "[redacted sensitive input]".to_string()
        } else {
            sanitize_single_line_text(summary, MAX_COOP_ENTRY_CHARS)
        };
        if clean_summary.is_empty() {
            return;
        }
        let line = sanitize_single_line_text(
            &format!("{clean_author}: {clean_summary}"),
            MAX_COOP_ENTRY_CHARS,
        );
        {
            let mut board = self.board.lock().unwrap_or_else(|e| e.into_inner());
            board.recent_peer_actions.push(line);
            if board.recent_peer_actions.len() > MAX_PEER_ACTIONS {
                let drop_n = board.recent_peer_actions.len() - MAX_PEER_ACTIONS;
                board.recent_peer_actions.drain(..drop_n);
            }
        }
        self.bump_revision();
    }

    /// Wipes all ephemeral notes, claims, and peer action logs (called on operator clear,
    /// session disposal, and Security Vault lock).
    pub fn clear_board(&self) {
        let changed = {
            let mut board = self.board.lock().unwrap_or_else(|e| e.into_inner());
            let had_data = !board.notes.is_empty()
                || !board.claims.is_empty()
                || !board.recent_peer_actions.is_empty();
            board.notes.clear();
            board.claims.clear();
            board.recent_peer_actions.clear();
            had_data
        };
        if changed {
            self.bump_revision();
        }
    }

    /// Formats the Shared Coordination Board as XML-escaped plain text ready to embed inside
    /// `<peer_coordination_board>...</peer_coordination_board>`. Returns `None` when empty.
    pub fn format_board_xml(&self) -> Option<String> {
        let snap = self.board_snapshot();
        if snap.notes.is_empty() && snap.claims.is_empty() && snap.recent_peer_actions.is_empty() {
            return None;
        }
        let mut lines = Vec::new();
        if !snap.claims.is_empty() {
            lines.push("Active Claims:".to_string());
            for c in &snap.claims {
                let region_str = c
                    .region
                    .map(|r| format!(" ({}x{} @ {},{})", r.width, r.height, r.x, r.y))
                    .unwrap_or_default();
                lines.push(format!(
                    "- [{}] {}{}",
                    xml_escape(&c.agent_label),
                    xml_escape(&c.target_key),
                    region_str
                ));
            }
        }
        if !snap.notes.is_empty() {
            lines.push("Notes:".to_string());
            for n in snap.notes.iter().rev().take(12).rev() {
                let kind_tag = match n.kind {
                    CoopBoardKind::Operator => "OPERATOR",
                    CoopBoardKind::Claim => "CLAIM",
                    CoopBoardKind::Done => "DONE",
                    CoopBoardKind::Note => "NOTE",
                };
                let tgt = n
                    .target
                    .as_deref()
                    .map(|t| format!(" ({})", xml_escape(t)))
                    .unwrap_or_default();
                lines.push(format!(
                    "- [{kind_tag}] {}{}: {}",
                    xml_escape(&n.author_label),
                    tgt,
                    xml_escape(&n.message)
                ));
            }
        }
        if !snap.recent_peer_actions.is_empty() {
            lines.push("Recent Peer Actions:".to_string());
            for a in snap.recent_peer_actions.iter().rev().take(8).rev() {
                lines.push(format!("- {}", xml_escape(a)));
            }
        }
        Some(lines.join("\n"))
    }

    /// Acquires the session's fair FIFO Cooperative Input Lease (abort-aware) and yields politely
    /// if the human operator sent live input within the last `HUMAN_INPUT_YIELD_MS`.
    pub async fn acquire_lease(
        self: &Arc<Self>,
        req: LeaseAcquireRequest,
        mut abort_rx: Option<watch::Receiver<bool>>,
        on_change: Option<LeaseBroadcastFn>,
    ) -> Result<InputLeaseGuard, String> {
        if let Some(ref rx) = abort_rx
            && *rx.borrow()
        {
            return Err("Stopped by user.".into());
        }

        // Register waiter BEFORE awaiting mutex so UI immediately shows queue order and RAII
        // drop removes the waiter cleanly if cancelled while waiting.
        let ticket = {
            let mut tr = self.tracker.lock().unwrap_or_else(|e| e.into_inner());
            let t = tr.next_ticket;
            tr.next_ticket = tr.next_ticket.wrapping_add(1).max(1);
            tr.waiters.push((
                t,
                LeaseWaiterInfo {
                    holder_id: req.holder_id.clone(),
                    agent_label: req.agent_label.clone(),
                    agent_color: req.agent_color.clone(),
                    action_summary: req.action_summary.clone(),
                },
            ));
            t
        };
        self.bump_revision();
        if let Some(ref cb) = on_change {
            cb(self.snapshot());
        }

        let mut waiter_guard = WaiterRegistrationGuard {
            coop: self.clone(),
            ticket,
            on_change: on_change.clone(),
            disarmed: false,
        };

        // Acquire FIFO async mutex (abort-aware).
        let owned_guard = match abort_rx.as_mut() {
            Some(rx) => {
                let lock_fut = self.input_lease.clone().lock_owned();
                tokio::pin!(lock_fut);
                tokio::select! {
                    biased;
                    _ = wait_abort(rx) => {
                        return Err("Stopped by user.".into());
                    }
                    guard = &mut lock_fut => guard,
                }
            }
            None => self.input_lease.clone().lock_owned().await,
        };

        // Polite human-preemption yield while holding FIFO turn (bounded so human typing/dragging
        // finishes smoothly without another queued agent jumping ahead of us).
        while let Some(rem) = self.human_yield_remaining() {
            let slice = rem.min(Duration::from_millis(50));
            match abort_rx.as_mut() {
                Some(rx) => {
                    tokio::select! {
                        biased;
                        _ = wait_abort(rx) => {
                            drop(owned_guard);
                            return Err("Stopped by user.".into());
                        }
                        _ = tokio::time::sleep(slice) => {}
                    }
                }
                None => tokio::time::sleep(slice).await,
            }
        }

        // Promote waiter -> active holder atomically under `tracker`.
        waiter_guard.disarmed = true;
        {
            let mut tr = self.tracker.lock().unwrap_or_else(|e| e.into_inner());
            tr.waiters.retain(|(t, _)| *t != ticket);
            tr.active = Some(ActiveInputLease {
                holder_id: req.holder_id,
                agent_label: req.agent_label,
                agent_color: req.agent_color,
                action_summary: req.action_summary,
                acquired_at_ms: Utc::now().timestamp_millis(),
            });
        }
        self.bump_revision();
        if let Some(ref cb) = on_change {
            cb(self.snapshot());
        }

        Ok(InputLeaseGuard {
            coop: self.clone(),
            _mutex_guard: Some(owned_guard),
            on_change,
            on_drop_release_modifiers: None,
        })
    }
}

async fn wait_abort(rx: &mut watch::Receiver<bool>) {
    loop {
        if *rx.borrow_and_update() {
            return;
        }
        if rx.changed().await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}

struct WaiterRegistrationGuard {
    coop: Arc<SessionCoopState>,
    ticket: u64,
    on_change: Option<LeaseBroadcastFn>,
    disarmed: bool,
}

impl Drop for WaiterRegistrationGuard {
    fn drop(&mut self) {
        if self.disarmed {
            return;
        }
        let removed = {
            let mut tr = self.coop.tracker.lock().unwrap_or_else(|e| e.into_inner());
            let before = tr.waiters.len();
            tr.waiters.retain(|(t, _)| *t != self.ticket);
            tr.waiters.len() != before
        };
        if removed {
            self.coop.bump_revision();
            if let Some(ref cb) = self.on_change {
                cb(self.coop.snapshot());
            }
        }
    }
}

/// RAII guard for an acquired per-session Cooperative Input Lease.
/// Clears active lease metadata, runs optional modifier-release hygiene, broadcasts the updated
/// lease snapshot, and releases the FIFO mutex strictly on drop.
pub struct InputLeaseGuard {
    coop: Arc<SessionCoopState>,
    _mutex_guard: Option<OwnedMutexGuard<()>>,
    on_change: Option<LeaseBroadcastFn>,
    on_drop_release_modifiers: Option<Box<dyn FnOnce() + Send>>,
}

impl InputLeaseGuard {
    /// Registers a modifier-release callback invoked right before the lease mutex drops
    /// (guarantees stuck Shift/Ctrl/Alt/Win/AltGr keys are cleared even on early return or error).
    pub fn set_modifier_cleanup(&mut self, cleanup: impl FnOnce() + Send + 'static) {
        self.on_drop_release_modifiers = Some(Box::new(cleanup));
    }
}

impl Drop for InputLeaseGuard {
    fn drop(&mut self) {
        // 1. Run modifier-release cleanup FIRST (wrapped in `catch_unwind`) while `tr.active` is
        //    still `Some` and `_mutex_guard` is still held — closing any micro-window where
        //    `wait_for_idle_before_observe()` sees `is_lease_active() == false` while key-ups are
        //    still in flight, while guaranteeing step 2 always clears `tr.active` even on panic.
        if let Some(cleanup) = self.on_drop_release_modifiers.take() {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(cleanup));
        }
        // 2. Clear active metadata (poison-safe) and notify UI listeners.
        {
            let mut tr = self.coop.tracker.lock().unwrap_or_else(|e| e.into_inner());
            tr.active = None;
        }
        self.coop.bump_revision();
        if let Some(ref cb) = self.on_change {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                cb(self.coop.snapshot());
            }));
        }
        // 3. Explicitly release the underlying FIFO mutex guard LAST so the next waiter enters
        //    only after metadata and modifier cleanup are completely finished, then wake any
        //    pre-observation screenshot barriers.
        let _ = self._mutex_guard.take();
        self.coop.lease_idle_notify.notify_waiters();
    }
}

/// Snapshot of desktop state captured right when an agent observes a frame for planning.
#[derive(Debug, Clone)]
pub struct ObservationStamp {
    pub input_epoch: u64,
    pub frame_seq: u64,
    pub region_sample: Option<FrameSample>,
    pub region: Option<ScreenRegion>,
}

/// Outcome of optimistic pre-execution freshness verification inside `input_lease`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FreshnessVerdict {
    Fresh,
    Stale { reason: String },
}

fn point_in_region(x: i32, y: i32, r: ScreenRegion) -> bool {
    if x < 0 || y < 0 {
        return false;
    }
    let ux = x as u32;
    let uy = y as u32;
    ux >= r.x
        && ux < r.x.saturating_add(r.width)
        && uy >= r.y
        && uy < r.y.saturating_add(r.height)
}

/// Returns `true` if `action` targets spatial coordinates strictly inside `region` (used to allow
/// disjoint-region fast-path execution when a peer mutated another part of the screen).
/// Keyboard-only actions (`TypeText`, `PressKey`, `Hotkey`, `ClipboardSet`) return `false`
/// because keyboard focus is desktop-global on Windows unless atomically re-focused.
pub fn action_targets_inside_region(action: &DesktopAction, region: ScreenRegion) -> bool {
    match action {
        DesktopAction::Click { x, y, .. }
        | DesktopAction::DoubleClick { x, y }
        | DesktopAction::RightClick { x, y }
        | DesktopAction::MoveMouse { x, y }
        | DesktopAction::Scroll { x, y, .. } => point_in_region(*x, *y, region),
        DesktopAction::Drag {
            from_x,
            from_y,
            to_x,
            to_y,
        } => point_in_region(*from_x, *from_y, region) && point_in_region(*to_x, *to_y, region),
        DesktopAction::ClickElement {
            resolved_x: Some(x),
            resolved_y: Some(y),
            ..
        }
        | DesktopAction::TypeElement {
            resolved_x: Some(x),
            resolved_y: Some(y),
            ..
        } => point_in_region(*x, *y, region),
        DesktopAction::Wait { .. }
        | DesktopAction::Screenshot
        | DesktopAction::InspectUi { .. }
        | DesktopAction::PostNote { .. }
        | DesktopAction::Finish { .. }
        | DesktopAction::SpawnAgents { .. } => true,
        _ => false,
    }
}

/// Returns `Some(reason)` if `action` has explicit spatial coordinates that fall OUTSIDE the
/// caller's declared `workspace_region`. Keyboard-only actions without coordinates return `None`.
pub fn check_action_workspace_bounds(
    action: &DesktopAction,
    region: ScreenRegion,
) -> Option<String> {
    let outside = match action {
        DesktopAction::Click { x, y, .. }
        | DesktopAction::DoubleClick { x, y }
        | DesktopAction::RightClick { x, y }
        | DesktopAction::MoveMouse { x, y }
        | DesktopAction::Scroll { x, y, .. } => !point_in_region(*x, *y, region),
        DesktopAction::Drag {
            from_x,
            from_y,
            to_x,
            to_y,
        } => !point_in_region(*from_x, *from_y, region) || !point_in_region(*to_x, *to_y, region),
        DesktopAction::ClickElement {
            resolved_x: Some(x),
            resolved_y: Some(y),
            ..
        }
        | DesktopAction::TypeElement {
            resolved_x: Some(x),
            resolved_y: Some(y),
            ..
        } => !point_in_region(*x, *y, region),
        _ => false,
    };
    if outside {
        Some(format!(
            "Action target falls outside assigned workspaceRegion ({}x{} @ ({}, {})).",
            region.width, region.height, region.x, region.y
        ))
    } else {
        None
    }
}

/// Bounded post-action frame-settle barrier run at the tail of an acquired `input_lease` so the
/// next queued agent observes the newly rendered desktop frame (`RgbaFrame.seq > pre_action_seq`).
pub async fn post_action_frame_settle(
    frame_rx: &mut watch::Receiver<Arc<RgbaFrame>>,
    pre_action_seq: u64,
    max_wait: Duration,
    mut abort_rx: Option<watch::Receiver<bool>>,
) -> u64 {
    let cur = frame_rx.borrow_and_update().seq;
    if cur > pre_action_seq || max_wait.is_zero() {
        return cur;
    }
    let deadline = tokio::time::Instant::now() + max_wait;
    loop {
        if let Some(ref rx) = abort_rx
            && *rx.borrow()
        {
            return frame_rx.borrow().seq;
        }
        match abort_rx.as_mut() {
            Some(rx) => {
                tokio::select! {
                    biased;
                    _ = wait_abort(rx) => return frame_rx.borrow().seq,
                    _ = tokio::time::sleep_until(deadline) => return frame_rx.borrow().seq,
                    res = frame_rx.changed() => {
                        if res.is_err() {
                            return frame_rx.borrow().seq;
                        }
                        let seq = frame_rx.borrow_and_update().seq;
                        if seq > pre_action_seq {
                            return seq;
                        }
                    }
                }
            }
            None => {
                tokio::select! {
                    biased;
                    _ = tokio::time::sleep_until(deadline) => return frame_rx.borrow().seq,
                    res = frame_rx.changed() => {
                        if res.is_err() {
                            return frame_rx.borrow().seq;
                        }
                        let seq = frame_rx.borrow_and_update().seq;
                        if seq > pre_action_seq {
                            return seq;
                        }
                    }
                }
            }
        }
    }
}

/// Optimistic pre-execution freshness gate (evaluated INSIDE `input_lease`):
/// - Fast path (0 ms): `current_epoch == stamp.input_epoch` -> `Fresh`.
/// - Disjoint workspace fast path: `stamp.region` + `stamp.region_sample` present AND action
///   targets inside `region` -> off-thread `visual_diff` check; if `!metrics.significant`, returns
///   `Fresh` so peers in disjoint quadrants never waste LLM retries!
/// - Otherwise returns `Stale { reason }` so the agent releases the lease and re-observes.
pub async fn evaluate_freshness(
    stamp: ObservationStamp,
    current_epoch: u64,
    current_frame: Arc<RgbaFrame>,
    desktop_width: u32,
    desktop_height: u32,
    action: &DesktopAction,
) -> FreshnessVerdict {
    if current_epoch == stamp.input_epoch {
        return FreshnessVerdict::Fresh;
    }

    if let (Some(region), Some(obs_sample)) = (stamp.region, stamp.region_sample)
        && action_targets_inside_region(action, region)
    {
        // Fail CLOSED if a peer or human bumped `input_epoch` yet no newer video frame has arrived
        // (`current_frame.seq <= stamp.frame_seq`), rather than falsely assuming nothing changed.
        if current_frame.seq <= stamp.frame_seq {
            return FreshnessVerdict::Stale {
                reason: format!(
                    "Desktop input occurred (epoch {} -> {}) without a newer rendered frame yet; re-observing fresh frame.",
                    stamp.input_epoch, current_epoch
                ),
            };
        }
        let diff_res = tokio::task::spawn_blocking(move || {
            let live_sample = extract_region_sample_from_rgba(
                &current_frame,
                desktop_width,
                desktop_height,
                region,
            );
            compare_frame_samples(&obs_sample, &live_sample, &FrameDiffOptions::default())
        })
        .await;
        if let Ok(metrics) = diff_res {
            if !metrics.significant {
                return FreshnessVerdict::Fresh;
            }
            return FreshnessVerdict::Stale {
                reason: format!(
                    "Assigned workspace region changed ({:.1}%, {} px) after peer/human input (epoch {} -> {}).",
                    metrics.changed_percent,
                    metrics.changed_pixels,
                    stamp.input_epoch,
                    current_epoch
                ),
            };
        }
    }

    FreshnessVerdict::Stale {
        reason: format!(
            "Desktop state changed (inputEpoch {} -> {}) while planning action; re-observing fresh frame.",
            stamp.input_epoch, current_epoch
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    #[test]
    fn sanitize_agent_label_and_color_and_palette() {
        assert_eq!(sanitize_agent_label("  Sky\u{202E}Painter\n1  "), "SkyPainter 1");
        assert_eq!(sanitize_agent_label(&"A".repeat(80)).chars().count(), 40);
        assert_eq!(
            sanitize_single_line_text("Line1\r\nLine2\u{2028}Line3\u{E0041}\u{202E}End", 120),
            "Line1 Line2 Line3End"
        );
        assert_eq!(sanitize_agent_color(" #22C55E "), Some("#22c55e".into()));
        assert_eq!(sanitize_agent_color("red"), None);
        assert_eq!(sanitize_agent_color("#12345g"), None);
        assert_eq!(agent_color_for_slot(0), "#22c55e");
        assert_eq!(agent_color_for_slot(7), "#fb923c");
        assert_eq!(agent_color_for_slot(8), "#22c55e");
    }

    #[test]
    fn auto_mode_refcount_restores_only_on_last_exit_and_respects_manual_override() {
        let mut tracker = AutoModeTracker::default();
        // First autonomous agent switches Human -> Autonomous
        assert!(tracker.acquire(ControlMode::Human));
        // Second autonomous agent sees session already Autonomous -> no switch
        assert!(!tracker.acquire(ControlMode::Autonomous));
        // First exits -> refcount drops 2 -> 1 -> must NOT restore yet
        assert_eq!(tracker.release(ControlMode::Autonomous), None);
        // Last exits -> refcount drops 1 -> 0 -> restores Human
        assert_eq!(
            tracker.release(ControlMode::Autonomous),
            Some(ControlMode::Human)
        );

        // If human manually switched to Watch while agent was running, never override Watch
        assert!(tracker.acquire(ControlMode::Human));
        assert_eq!(tracker.release(ControlMode::Watch), None);
    }

    #[tokio::test]
    async fn fifo_lease_ordering_abort_cleanup_modifier_drop_and_human_yield() {
        let coop = Arc::new(SessionCoopState::new());
        let order = Arc::new(Mutex::new(Vec::<String>::new()));

        let mut g1 = coop
            .acquire_lease(
                LeaseAcquireRequest::for_agent("r1", "Agent 1", "#22c55e", "Click A"),
                None,
                None,
            )
            .await
            .expect("lease 1");
        let mod_cleaned = Arc::new(AtomicBool::new(false));
        let mod_cleaned_c = mod_cleaned.clone();
        g1.set_modifier_cleanup(move || {
            mod_cleaned_c.store(true, Ordering::Release);
        });
        assert!(coop.is_lease_active());

        // Spawn waiter 2 (will succeed first) and waiter 3 (aborted mid-wait) and waiter 4 (succeeds second)
        let coop2 = coop.clone();
        let ord2 = order.clone();
        let t2 = tokio::spawn(async move {
            let _g = coop2
                .acquire_lease(
                    LeaseAcquireRequest::for_agent("r2", "Agent 2", "#38bdf8", "Click B"),
                    None,
                    None,
                )
                .await
                .expect("lease 2");
            ord2.lock().unwrap().push("r2".into());
        });
        // Give t2 time to enqueue first
        while coop.snapshot().waiters.is_empty() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }

        let (abort3_tx, abort3_rx) = watch::channel(false);
        let coop3 = coop.clone();
        let t3 = tokio::spawn(async move {
            coop3
                .acquire_lease(
                    LeaseAcquireRequest::for_agent("r3", "Agent 3", "#f59e0b", "Click C"),
                    Some(abort3_rx),
                    None,
                )
                .await
        });
        while coop.snapshot().waiters.len() < 2 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }

        let coop4 = coop.clone();
        let ord4 = order.clone();
        let t4 = tokio::spawn(async move {
            let _g = coop4
                .acquire_lease(
                    LeaseAcquireRequest::for_agent("r4", "Agent 4", "#a78bfa", "Click D"),
                    None,
                    None,
                )
                .await
                .expect("lease 4");
            ord4.lock().unwrap().push("r4".into());
        });
        while coop.snapshot().waiters.len() < 3 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }

        // Abort waiter 3 while queued -> waiter 3 must exit cleanly and disappear from waiters list
        let _ = abort3_tx.send(true);
        assert!(t3.await.unwrap().is_err());
        assert_eq!(coop.snapshot().waiters.len(), 2);

        // Drop lease 1 -> modifier cleanup runs, then r2 then r4 run in strict FIFO order
        drop(g1);
        assert!(mod_cleaned.load(Ordering::Acquire));
        t2.await.unwrap();
        t4.await.unwrap();
        assert_eq!(*order.lock().unwrap(), vec!["r2".to_string(), "r4".to_string()]);
        assert!(!coop.is_lease_active());

        // Panic inside custom modifier cleanup still clears active state and releases mutex
        {
            let mut g_panic = coop
                .acquire_lease(
                    LeaseAcquireRequest::for_agent("rp", "Panic Test", "#22c55e", "Type"),
                    None,
                    None,
                )
                .await
                .expect("panic lease");
            g_panic.set_modifier_cleanup(|| panic!("simulated cleanup panic"));
        }
        assert!(!coop.is_lease_active());

        // Live human input bumps epoch + revision, makes acquire_lease politely yield, and
        // supports clean abort cancellation during the yield window!
        let ep_before = coop.input_epoch();
        let rev_before = coop.revision();
        coop.record_human_input();
        assert_eq!(coop.input_epoch(), ep_before + 1);
        assert!(coop.revision() > rev_before);
        assert!(coop.human_yield_remaining().is_some());

        // Abort during human yield exits immediately instead of waiting full 600ms
        let (abort_y_tx, abort_y_rx) = watch::channel(false);
        let coop_y = coop.clone();
        let yield_abort_start = Instant::now();
        let t_abort_y = tokio::spawn(async move {
            coop_y
                .acquire_lease(
                    LeaseAcquireRequest::for_agent("ry", "Yield Abort", "#fb7185", "Click"),
                    Some(abort_y_rx),
                    None,
                )
                .await
        });
        tokio::time::sleep(Duration::from_millis(40)).await;
        let _ = abort_y_tx.send(true);
        assert!(t_abort_y.await.unwrap().is_err());
        assert!(
            yield_abort_start.elapsed() < Duration::from_millis(350),
            "abort during human yield must exit promptly"
        );
        assert!(!coop.is_lease_active());

        // Non-aborted acquire waits out the remaining human yield window cleanly
        coop.record_human_input();
        let yield_wait_start = Instant::now();
        let _g_after = coop
            .acquire_lease(
                LeaseAcquireRequest::for_agent("ra", "After Yield", "#22d3ee", "Click"),
                None,
                None,
            )
            .await
            .expect("acquire after yield");
        assert!(
            yield_wait_start.elapsed() >= Duration::from_millis(HUMAN_INPUT_YIELD_MS - 100),
            "acquire_lease must politely yield across live human input window"
        );
    }

    #[tokio::test]
    async fn freshness_gate_disjoint_vs_overlapping_and_barriers() {
        let coop = Arc::new(SessionCoopState::new());

        // 1. Pre-observation barrier returns immediately when idle, waits cleanly when held,
        //    and aborts promptly if cancelled while waiting.
        let t0 = Instant::now();
        coop.wait_for_idle_before_observe(None, Duration::from_millis(500))
            .await;
        assert!(t0.elapsed() < Duration::from_millis(50));

        let g = coop
            .acquire_lease(
                LeaseAcquireRequest::for_agent("r1", "Agent 1", "#22c55e", "Draw"),
                None,
                None,
            )
            .await
            .unwrap();
        let (obs_abort_tx, obs_abort_rx) = watch::channel(false);
        let coop_ab = coop.clone();
        let abort_wait_task = tokio::spawn(async move {
            let start = Instant::now();
            coop_ab
                .wait_for_idle_before_observe(Some(obs_abort_rx), Duration::from_millis(1500))
                .await;
            start.elapsed()
        });
        tokio::time::sleep(Duration::from_millis(30)).await;
        let _ = obs_abort_tx.send(true);
        assert!(
            abort_wait_task.await.unwrap() < Duration::from_millis(300),
            "wait_for_idle_before_observe must cancel promptly on abort"
        );

        let coop_w = coop.clone();
        let wait_task = tokio::spawn(async move {
            let start = Instant::now();
            coop_w
                .wait_for_idle_before_observe(None, Duration::from_millis(1000))
                .await;
            start.elapsed()
        });
        tokio::time::sleep(Duration::from_millis(60)).await;
        drop(g);
        let waited = wait_task.await.unwrap();
        assert!(waited >= Duration::from_millis(45) && waited < Duration::from_millis(500));

        // 1b. Passive human hover (mask 0 -> 0) must NOT bump input_epoch, while press/drag/release do!
        let ep_hover = coop.input_epoch();
        coop.record_human_mouse(0);
        coop.record_human_mouse(0);
        assert_eq!(coop.input_epoch(), ep_hover, "passive hover must not bump input_epoch");
        coop.record_human_mouse(1);
        assert_eq!(coop.input_epoch(), ep_hover + 1, "button press must bump input_epoch");
        coop.record_human_mouse(0);
        assert_eq!(coop.input_epoch(), ep_hover + 2, "button release must bump input_epoch");
        coop.record_human_mouse(0);
        assert_eq!(coop.input_epoch(), ep_hover + 2, "hover after release must not bump input_epoch");

        // 2. Post-action frame settle returns immediately on seq advance, bounds static frames,
        //    and cancels promptly on abort!
        let f1 = Arc::new(RgbaFrame {
            width: 64,
            height: 64,
            data: Arc::new(vec![10u8; 64 * 64 * 4]),
            seq: 1,
        });
        let (ftx, mut frx) = watch::channel(f1.clone());
        let ftx_c = ftx.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(30)).await;
            ftx_c.send_replace(Arc::new(RgbaFrame {
                width: 64,
                height: 64,
                data: Arc::new(vec![20u8; 64 * 64 * 4]),
                seq: 2,
            }));
        });
        let settled = post_action_frame_settle(&mut frx, 1, Duration::from_millis(280), None).await;
        assert_eq!(settled, 2);

        // Static frame bounds cleanly at max_wait
        let static_start = Instant::now();
        let static_seq =
            post_action_frame_settle(&mut frx, 2, Duration::from_millis(70), None).await;
        assert_eq!(static_seq, 2);
        assert!(
            static_start.elapsed() >= Duration::from_millis(50)
                && static_start.elapsed() < Duration::from_millis(300)
        );

        // Abort cancels frame settle promptly without waiting out max_wait
        let (s_abort_tx, s_abort_rx) = watch::channel(false);
        let mut frx_ab = ftx.subscribe();
        let ab_start = Instant::now();
        let ab_task = tokio::spawn(async move {
            post_action_frame_settle(&mut frx_ab, 2, Duration::from_millis(500), Some(s_abort_rx))
                .await
        });
        tokio::time::sleep(Duration::from_millis(25)).await;
        let _ = s_abort_tx.send(true);
        assert_eq!(ab_task.await.unwrap(), 2);
        assert!(ab_start.elapsed() < Duration::from_millis(250));

        // 3. Optimistic freshness evaluation:
        //    - Unchanged epoch -> Fresh (fast path)
        //    - Disjoint right-half mutation while left-half region is unchanged -> Fresh!
        //    - Mutation inside left-half region -> Stale!
        //    - Unscoped desktop after epoch bump -> Stale!
        let mut buf_base = vec![0u8; 100 * 100 * 4];
        for px in buf_base.as_chunks_mut::<4>().0 {
            px.copy_from_slice(&[30, 30, 30, 255]);
        }
        let frame_base = Arc::new(RgbaFrame {
            width: 100,
            height: 100,
            data: Arc::new(buf_base.clone()),
            seq: 10,
        });
        let left_region = ScreenRegion {
            x: 0,
            y: 0,
            width: 50,
            height: 100,
        };
        let left_sample = extract_region_sample_from_rgba(&frame_base, 100, 100, left_region);
        let click_left = DesktopAction::Click {
            x: 20,
            y: 40,
            button: None,
        };

        // Fast path: same epoch
        assert_eq!(
            evaluate_freshness(
                ObservationStamp {
                    input_epoch: 5,
                    frame_seq: 10,
                    region_sample: Some(left_sample.clone()),
                    region: Some(left_region),
                },
                5,
                frame_base.clone(),
                100,
                100,
                &click_left,
            )
            .await,
            FreshnessVerdict::Fresh
        );

        // Epoch bumped while frame seq has NOT yet advanced -> fail CLOSED (Stale!)
        assert!(matches!(
            evaluate_freshness(
                ObservationStamp {
                    input_epoch: 5,
                    frame_seq: 10,
                    region_sample: Some(left_sample.clone()),
                    region: Some(left_region),
                },
                6,
                frame_base,
                100,
                100,
                &click_left,
            )
            .await,
            FreshnessVerdict::Stale { .. }
        ));

        // Disjoint right-half painted white (x=60..95) -> left_region unchanged -> Fresh!
        let mut buf_right_changed = buf_base.clone();
        for y in 10..90 {
            for x in 60..95 {
                let off = (y * 100 + x) * 4;
                buf_right_changed[off..off + 4].copy_from_slice(&[240, 240, 240, 255]);
            }
        }
        let frame_right_changed = Arc::new(RgbaFrame {
            width: 100,
            height: 100,
            data: Arc::new(buf_right_changed),
            seq: 11,
        });
        assert_eq!(
            evaluate_freshness(
                ObservationStamp {
                    input_epoch: 5,
                    frame_seq: 10,
                    region_sample: Some(left_sample.clone()),
                    region: Some(left_region),
                },
                6,
                frame_right_changed.clone(),
                100,
                100,
                &click_left,
            )
            .await,
            FreshnessVerdict::Fresh
        );

        // Keyboard-only action on epoch bump is conservatively Stale (global focus)
        let type_act = DesktopAction::TypeText {
            text: "hi".into(),
            submit: None,
            newline_mode: None,
            method: None,
            restore_clipboard: None,
        };
        assert!(matches!(
            evaluate_freshness(
                ObservationStamp {
                    input_epoch: 5,
                    frame_seq: 10,
                    region_sample: Some(left_sample.clone()),
                    region: Some(left_region),
                },
                6,
                frame_right_changed,
                100,
                100,
                &type_act,
            )
            .await,
            FreshnessVerdict::Stale { .. }
        ));

        // Overlapping left-half painted white -> Stale!
        let mut buf_left_changed = buf_base;
        for y in 10..60 {
            for x in 5..45 {
                let off = (y * 100 + x) * 4;
                buf_left_changed[off..off + 4].copy_from_slice(&[250, 250, 250, 255]);
            }
        }
        let frame_left_changed = Arc::new(RgbaFrame {
            width: 100,
            height: 100,
            data: Arc::new(buf_left_changed),
            seq: 12,
        });
        assert!(matches!(
            evaluate_freshness(
                ObservationStamp {
                    input_epoch: 5,
                    frame_seq: 10,
                    region_sample: Some(left_sample),
                    region: Some(left_region),
                },
                6,
                frame_left_changed.clone(),
                100,
                100,
                &click_left,
            )
            .await,
            FreshnessVerdict::Stale { .. }
        ));

        // Unscoped shared desktop on epoch bump -> Stale!
        assert!(matches!(
            evaluate_freshness(
                ObservationStamp {
                    input_epoch: 5,
                    frame_seq: 10,
                    region_sample: None,
                    region: None,
                },
                6,
                frame_left_changed,
                100,
                100,
                &click_left,
            )
            .await,
            FreshnessVerdict::Stale { .. }
        ));
    }

    #[test]
    fn coop_board_bounds_claims_redaction_xml_escape_and_clear() {
        let coop = SessionCoopState::new();

        // 1. Notes enforce MAX_COOP_NOTES ring, 240-char cap, bidi/control strip, and empty rejection
        assert!(
            coop.post_board_note(None, "Agent 1", "#22c55e", CoopBoardKind::Note, None, "   \n ")
                .is_err()
        );
        for i in 0..(MAX_COOP_NOTES + 5) {
            let note = coop
                .post_board_note(
                    Some("run-1"),
                    "Agent\u{202E}1",
                    "#22c55e",
                    CoopBoardKind::Note,
                    None,
                    &format!("Note {i} <script>&\"'{}", "x".repeat(300)),
                )
                .expect("post note");
            assert!(note.message.chars().count() <= MAX_COOP_ENTRY_CHARS);
            assert!(!note.author_label.contains('\u{202E}'));
        }
        assert_eq!(coop.board_snapshot().notes.len(), MAX_COOP_NOTES);

        // 2. Claims prevent cross-agent stealing, allow owner re-claim/done, and auto-release on run exit
        let c1 = coop
            .claim_board_target(
                "run-1",
                "Agent 1",
                "#22c55e",
                "Billing Form",
                Some(ScreenRegion {
                    x: 10,
                    y: 20,
                    width: 300,
                    height: 200,
                }),
                Some("Filling billing"),
            )
            .expect("claim 1");
        assert_eq!(c1.target_key, "Billing Form");

        // Different run cannot steal case-insensitive target or mark it done
        assert!(
            coop.claim_board_target("run-2", "Agent 2", "#38bdf8", "billing form", None, None)
                .is_err()
        );
        assert!(
            coop.complete_board_claim(Some("run-2"), "Agent 2", "#38bdf8", "billing form", None)
                .is_err()
        );
        // Whitespace-only owner id must fail closed instead of bypassing owner check
        assert!(
            coop.complete_board_claim(Some("   "), "Agent 2", "#38bdf8", "billing form", None)
                .is_err()
        );
        // Same owner can re-claim and complete
        assert!(
            coop.claim_board_target("run-1", "Agent 1", "#22c55e", "Billing Form", None, None)
                .is_ok()
        );
        assert!(
            coop.complete_board_claim(Some("run-1"), "Agent 1", "#22c55e", "Billing Form", None)
                .expect("owner done")
        );
        assert!(coop.board_snapshot().claims.is_empty());

        // Claim cap enforcement + auto-release on stop
        for i in 0..MAX_COOP_CLAIMS {
            coop.claim_board_target(
                if i < 2 { "run-auto" } else { "run-other" },
                "Worker",
                "#38bdf8",
                &format!("slot-{i}"),
                None,
                None,
            )
            .expect("claim within cap");
        }
        assert!(
            coop.claim_board_target("run-extra", "Extra", "#f59e0b", "slot-overflow", None, None)
                .is_err()
        );
        assert_eq!(coop.release_claims_for_run("run-auto"), 2);
        assert_eq!(coop.board_snapshot().claims.len(), MAX_COOP_CLAIMS - 2);

        // 3. Peer action redaction & XML escaping
        coop.record_peer_action("Agent 1", "Typed SuperSecret123!", true);
        coop.record_peer_action("Agent 2", "Clicked <Submit> & \"OK\"", false);
        let snap = coop.board_snapshot();
        assert!(
            snap.recent_peer_actions
                .iter()
                .all(|l| !l.contains("SuperSecret123!"))
        );
        assert!(
            snap.recent_peer_actions
                .iter()
                .any(|l| l.contains("[redacted sensitive input]"))
        );
        let xml = coop.format_board_xml().expect("non-empty board xml");
        assert!(xml.contains("&lt;Submit&gt; &amp; &quot;OK&quot;"));
        assert!(!xml.contains("<script>"));
        assert!(!xml.contains("SuperSecret123!"));

        // 4. Clear wipes everything cleanly
        coop.clear_board();
        assert!(coop.format_board_xml().is_none());
        let empty = coop.board_snapshot();
        assert!(empty.notes.is_empty());
        assert!(empty.claims.is_empty());
        assert!(empty.recent_peer_actions.is_empty());
    }
}
