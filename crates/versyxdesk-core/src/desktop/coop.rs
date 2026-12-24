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

use crate::types::{
    ActiveInputLease, ControlMode, LeaseWaiterInfo, SessionLeaseSnapshot,
};
use chrono::Utc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{OwnedMutexGuard, watch};

/// Default per-session cooperative agent limit (configurable `1..=8` in `AgentDefaultsConfig`).
pub const DEFAULT_MAX_AGENTS_PER_SESSION: u32 = 4;
/// Hard upper bound for configurable `agent.maxAgentsPerSession`.
pub const MAX_AGENTS_PER_SESSION_HARD_CAP: u32 = 8;
/// Global hard ceiling across all simultaneously open remote sessions.
pub const MAX_TOTAL_ACTIVE_AGENT_RUNS: usize = 24;
/// Polite yield window (ms) after live human mouse/keyboard input before a queued agent injects.
pub const HUMAN_INPUT_YIELD_MS: u64 = 600;
/// Maximum UTF-8 characters for a sanitized agent display label.
pub const MAX_AGENT_LABEL_CHARS: usize = 40;
/// Maximum UTF-8 characters for a lease action summary.
const MAX_LEASE_SUMMARY_CHARS: usize = 120;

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

/// Callback invoked whenever a lease is acquired or released so the owning `DesktopSession`
/// can broadcast `SessionStreamEvent::AgentLeaseUpdate` without creating circular imports.
pub type LeaseBroadcastFn = Arc<dyn Fn(SessionLeaseSnapshot) + Send + Sync>;

/// Per-session cooperative coordination engine owned by `DesktopSession`.
pub struct SessionCoopState {
    input_lease: Arc<tokio::sync::Mutex<()>>,
    input_epoch: AtomicU64,
    human_input_epoch: AtomicU64,
    /// Monotonic anchor for `human_yield_until_ms` (immune to NTP / wall-clock jumps).
    monotonic_origin: Instant,
    /// Elapsed milliseconds since `monotonic_origin` until which queued agents politely yield
    /// (`0` = no active yield window).
    human_yield_until_ms: AtomicU64,
    revision: AtomicU64,
    tracker: Mutex<LeaseTrackerState>,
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
            input_epoch: AtomicU64::new(1),
            human_input_epoch: AtomicU64::new(0),
            monotonic_origin: Instant::now(),
            human_yield_until_ms: AtomicU64::new(0),
            revision: AtomicU64::new(1),
            tracker: Mutex::new(LeaseTrackerState {
                active: None,
                waiters: Vec::new(),
                next_ticket: 1,
            }),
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

    pub fn snapshot(&self) -> SessionLeaseSnapshot {
        let tr = self.tracker.lock().unwrap_or_else(|e| e.into_inner());
        SessionLeaseSnapshot {
            input_epoch: self.input_epoch.load(Ordering::Acquire),
            active: tr.active.clone(),
            waiters: tr.waiters.iter().map(|(_, w)| w.clone()).collect(),
        }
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
            let mut tr = self.tracker.lock().unwrap();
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
            let mut tr = self.tracker.lock().unwrap();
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
        // 1. Clear active metadata FIRST (poison-safe) so `tr.active` can never get stuck even if
        //    a custom cleanup hook panics.
        {
            let mut tr = self.coop.tracker.lock().unwrap_or_else(|e| e.into_inner());
            tr.active = None;
        }
        // 2. Run modifier-release cleanup while STILL holding `_mutex_guard` so the next queued
        //    FIFO waiter observes clean key state, catching panics to prevent double-panic aborts.
        if let Some(cleanup) = self.on_drop_release_modifiers.take() {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(cleanup));
        }
        self.coop.bump_revision();
        if let Some(ref cb) = self.on_change {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                cb(self.coop.snapshot());
            }));
        }
        // 3. Explicitly release the underlying FIFO mutex guard LAST so the next waiter enters
        //    only after metadata and modifier cleanup are completely finished.
        let _ = self._mutex_guard.take();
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
}
