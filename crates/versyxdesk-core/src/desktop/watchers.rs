//! Visual Region Watchers & Smart Alerts ("Watch This Region").
//!
//! Strictly human-only (GPUI + local REST API; NEVER exposed on MCP).
//! Reuses `visual_diff` and offline WinRT `Windows.Media.Ocr` (`ocr.rs`) on `spawn_blocking`
//! to monitor rectangular screen regions on any live session and fire local notifications
//! (plus optional non-secret Playbook triggers) when visuals change, settle, or match an OCR pattern.
//!
//! Safety & lifecycle invariants:
//! - Bounded: `MAX_WATCHERS_PER_SESSION = 8`, `MAX_TOTAL_WATCHERS = 24`, `MAX_RECENT_ALERTS = 32`.
//! - Per-watcher tasks hold ONLY `Weak<DesktopSession>` (zero session leaks).
//! - Paused / one-shot triggered watchers park on `watch::Receiver::changed()` at 0% CPU.
//! - OCR pattern matching is pure-Rust linear-time (`Contains` / `Exact` / `Wildcard` `*`, `?`, `|`)
//!   with zero regex engine and zero ReDoS risk.
//! - Playbook auto-triggers reject any Playbook containing `secret: true` parameters and fail closed
//!   whenever the Security Vault is locked.

use crate::agent::runner::{AGENT_RUNNER, StartAgentRunInput};
use crate::desktop::ocr::run_local_windows_ocr;
use crate::desktop::session_manager::{DesktopSession, SESSION_MANAGER};
use crate::desktop::visual_diff::{
    FrameDiffOptions, FrameSample, PartialRegion, compare_frame_samples,
    extract_region_sample_from_rgba, normalize_region,
};
use crate::playbooks::{RenderedPlaybook, render_playbook_for_execution};
use crate::store::config::CONFIG_STORE;
use crate::types::{
    ActionSource, OcrMatchMode, PlaybookKind, RegionWatcherAlert, RegionWatcherInfo,
    RegionWatcherStatus, RegionWatcherTrigger, ScreenRegion, SessionStreamEvent,
};
use chrono::Utc;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, Weak};
use std::time::{Duration, Instant};
use tokio::sync::watch;

pub const MAX_WATCHERS_PER_SESSION: usize = 8;
pub const MAX_TOTAL_WATCHERS: usize = 24;
pub const MAX_RECENT_ALERTS: usize = 32;
pub const MIN_POLL_INTERVAL_MS: u64 = 500;
pub const MAX_POLL_INTERVAL_MS: u64 = 60_000;
pub const DEFAULT_POLL_INTERVAL_MS: u64 = 1_500;
pub const MIN_COOLDOWN_MS: u64 = 1_000;
pub const MAX_COOLDOWN_MS: u64 = 3_600_000;
pub const DEFAULT_COOLDOWN_MS: u64 = 10_000;
pub const MIN_QUIET_MS: u64 = 500;
pub const MAX_QUIET_MS: u64 = 300_000;
pub const DEFAULT_QUIET_MS: u64 = 3_000;
pub const MAX_WATCHER_NAME_CHARS: usize = 80;
pub const MAX_OCR_PATTERN_CHARS: usize = 256;
const DEFAULT_CHANGE_THRESHOLD_RATIO: f64 = 0.005; // 0.5%

#[derive(Debug, Clone)]
pub struct CreateRegionWatcherInput {
    pub name: String,
    pub region: Option<ScreenRegion>,
    pub region_name: Option<String>,
    pub trigger: RegionWatcherTrigger,
    pub poll_interval_ms: Option<u64>,
    pub cooldown_ms: Option<u64>,
    pub repeating: bool,
    pub notify_toast: bool,
    pub trigger_playbook_id: Option<String>,
    pub playbook_params: HashMap<String, String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatcherToggleAction {
    Toggle,
    Pause,
    Resume,
    Rearm,
}

#[derive(Debug, Clone)]
pub enum RegionWatcherError {
    Locked(String),
    NotFound(String),
    LimitReached(String),
    Invalid(String),
}

impl std::fmt::Display for RegionWatcherError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Locked(m) | Self::NotFound(m) | Self::LimitReached(m) | Self::Invalid(m) => {
                f.write_str(m)
            }
        }
    }
}

impl std::error::Error for RegionWatcherError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WatcherControl {
    Armed { generation: u64 },
    Paused,
    Cancelled,
}

struct WatcherEntry {
    info: RegionWatcherInfo,
    playbook_params: HashMap<String, String>,
    ctrl_tx: watch::Sender<WatcherControl>,
    generation: u64,
}

pub struct RegionWatcherManager {
    watchers: Mutex<Vec<WatcherEntry>>,
    alerts: Mutex<Vec<RegionWatcherAlert>>,
    revision: AtomicU64,
}

impl RegionWatcherManager {
    pub fn new() -> Self {
        Self {
            watchers: Mutex::new(Vec::new()),
            alerts: Mutex::new(Vec::new()),
            revision: AtomicU64::new(1),
        }
    }

    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }

    fn bump_revision(&self) {
        self.revision.fetch_add(1, Ordering::Release);
    }

    pub fn list_all_watchers(&self) -> Vec<RegionWatcherInfo> {
        self.watchers
            .lock()
            .unwrap()
            .iter()
            .map(|e| e.info.clone())
            .collect()
    }

    pub fn list_session_watchers(&self, session_id: &str) -> Vec<RegionWatcherInfo> {
        self.watchers
            .lock()
            .unwrap()
            .iter()
            .filter(|e| e.info.session_id == session_id)
            .map(|e| e.info.clone())
            .collect()
    }

    pub fn list_recent_alerts(&self) -> Vec<RegionWatcherAlert> {
        self.alerts.lock().unwrap().clone()
    }

    pub fn dismiss_alert(&self, alert_id: &str) -> bool {
        let mut alerts = self.alerts.lock().unwrap();
        if let Some(pos) = alerts.iter().position(|a| a.alert_id == alert_id) {
            alerts.remove(pos);
            drop(alerts);
            self.bump_revision();
            true
        } else {
            false
        }
    }

    pub fn clear_alerts(&self) {
        let mut alerts = self.alerts.lock().unwrap();
        let had = !alerts.is_empty();
        alerts.clear();
        drop(alerts);
        if had {
            self.bump_revision();
        }
    }

    pub fn create_watcher(
        &self,
        session_id: &str,
        input: CreateRegionWatcherInput,
    ) -> Result<RegionWatcherInfo, RegionWatcherError> {
        if CONFIG_STORE.is_vault_locked() {
            return Err(RegionWatcherError::Locked(
                "Unlock the Security Vault before creating a Region Watcher.".into(),
            ));
        }

        let session = SESSION_MANAGER
            .get_session(session_id)
            .filter(|s| !s.is_disposed())
            .ok_or_else(|| RegionWatcherError::NotFound(format!("Session not found: {session_id}")))?;

        let name = input.name.trim().to_string();
        if name.is_empty() {
            return Err(RegionWatcherError::Invalid(
                "Watcher name cannot be empty.".into(),
            ));
        }
        if name.chars().count() > MAX_WATCHER_NAME_CHARS {
            return Err(RegionWatcherError::Invalid(format!(
                "Watcher name must be at most {MAX_WATCHER_NAME_CHARS} characters."
            )));
        }

        let (dw, dh) = session.dimensions();
        let (resolved_region, resolved_region_name) =
            resolve_watcher_region(&session, input.region, input.region_name.as_deref(), dw, dh)?;

        let trigger = sanitize_and_validate_trigger(input.trigger)?;

        // Validate optional Playbook auto-trigger (strictly rejects secret: true parameters & host mismatches)
        let trigger_playbook_id = input
            .trigger_playbook_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let validated_params = if let Some(ref pb_id) = trigger_playbook_id {
            let pb = CONFIG_STORE.get_playbook(pb_id).ok_or_else(|| {
                RegionWatcherError::NotFound(format!("Playbook not found: {pb_id}"))
            })?;
            if pb.params.iter().any(|p| p.secret) {
                return Err(RegionWatcherError::Invalid(
                    "Playbooks with secret parameters cannot be bound to Region Watchers.".into(),
                ));
            }
            if let Some(ref scoped_hid) = pb.host_id
                && scoped_hid != &session.host.id
            {
                return Err(RegionWatcherError::Invalid(format!(
                    "Playbook \"{}\" is scoped to a different host and cannot be bound to this session's watcher.",
                    pb.name
                )));
            }
            // Validate required parameters eagerly so misconfigurations fail immediately
            let _ = render_playbook_for_execution(&pb, &input.playbook_params)
                .map_err(RegionWatcherError::Invalid)?;
            input.playbook_params
        } else {
            HashMap::new()
        };

        let poll_interval_ms = input
            .poll_interval_ms
            .unwrap_or(DEFAULT_POLL_INTERVAL_MS)
            .clamp(MIN_POLL_INTERVAL_MS, MAX_POLL_INTERVAL_MS);
        let cooldown_ms = input
            .cooldown_ms
            .unwrap_or(DEFAULT_COOLDOWN_MS)
            .clamp(MIN_COOLDOWN_MS, MAX_COOLDOWN_MS);

        let watcher_id = format!("watch-{}", &uuid::Uuid::new_v4().to_string()[..8]);
        let info = RegionWatcherInfo {
            id: watcher_id.clone(),
            session_id: session.id.clone(),
            host_id: session.host.id.clone(),
            host_name: session.host.name.clone(),
            name,
            region: resolved_region,
            region_name: resolved_region_name,
            trigger,
            poll_interval_ms,
            cooldown_ms,
            repeating: input.repeating,
            notify_toast: input.notify_toast,
            trigger_playbook_id,
            status: RegionWatcherStatus::Armed,
            trigger_count: 0,
            created_at: Utc::now().to_rfc3339(),
            last_checked_at: None,
            last_triggered_at: None,
            last_diff_ratio: None,
            last_ocr_snippet: None,
            last_error: None,
        };

        let (ctrl_tx, ctrl_rx) = watch::channel(WatcherControl::Armed { generation: 1 });
        {
            let mut list = self.watchers.lock().unwrap();
            if list.len() >= MAX_TOTAL_WATCHERS {
                return Err(RegionWatcherError::LimitReached(format!(
                    "At most {MAX_TOTAL_WATCHERS} Region Watchers can be active across all sessions."
                )));
            }
            let session_count = list
                .iter()
                .filter(|e| e.info.session_id == session.id)
                .count();
            if session_count >= MAX_WATCHERS_PER_SESSION {
                return Err(RegionWatcherError::LimitReached(format!(
                    "At most {MAX_WATCHERS_PER_SESSION} Region Watchers can be active per session."
                )));
            }
            list.push(WatcherEntry {
                info: info.clone(),
                playbook_params: validated_params,
                ctrl_tx,
                generation: 1,
            });
        }
        self.bump_revision();
        session.broadcast_event(SessionStreamEvent::RegionWatcherUpdate {
            watcher: Box::new(info.clone()),
        });

        let weak_sess = Arc::downgrade(&session);
        let id_bg = watcher_id.clone();
        tokio::spawn(async move {
            run_region_watcher_task(id_bg, weak_sess, ctrl_rx).await;
        });

        Ok(info)
    }

    pub fn toggle_watcher(
        &self,
        session_id: &str,
        watcher_id: &str,
        action: WatcherToggleAction,
    ) -> Option<RegionWatcherInfo> {
        let mut list = self.watchers.lock().unwrap();
        let entry = list
            .iter_mut()
            .find(|e| e.info.id == watcher_id && e.info.session_id == session_id)?;

        let next_status = match action {
            WatcherToggleAction::Pause => RegionWatcherStatus::Paused,
            WatcherToggleAction::Resume | WatcherToggleAction::Rearm => RegionWatcherStatus::Armed,
            WatcherToggleAction::Toggle => match entry.info.status {
                RegionWatcherStatus::Armed => RegionWatcherStatus::Paused,
                RegionWatcherStatus::Paused
                | RegionWatcherStatus::Triggered
                | RegionWatcherStatus::Error => RegionWatcherStatus::Armed,
            },
        };

        entry.info.status = next_status;
        if next_status == RegionWatcherStatus::Armed {
            entry.info.last_error = None;
            entry.generation = entry.generation.wrapping_add(1).max(1);
            let _ = entry.ctrl_tx.send(WatcherControl::Armed {
                generation: entry.generation,
            });
        } else {
            let _ = entry.ctrl_tx.send(WatcherControl::Paused);
        }

        let updated = entry.info.clone();
        drop(list);
        self.bump_revision();
        if let Some(sess) = SESSION_MANAGER.get_session(session_id) {
            sess.broadcast_event(SessionStreamEvent::RegionWatcherUpdate {
                watcher: Box::new(updated.clone()),
            });
        }
        Some(updated)
    }

    pub fn delete_watcher(&self, session_id: &str, watcher_id: &str) -> bool {
        let removed = {
            let mut list = self.watchers.lock().unwrap();
            list.iter()
                .position(|e| e.info.id == watcher_id && e.info.session_id == session_id)
                .map(|pos| list.remove(pos))
        };
        if let Some(entry) = removed {
            let _ = entry.ctrl_tx.send(WatcherControl::Cancelled);
            self.bump_revision();
            true
        } else {
            false
        }
    }

    /// Cancels and removes all Region Watchers (and alerts) belonging to `session_id`.
    pub fn remove_session_watchers(&self, session_id: &str) -> usize {
        let removed: Vec<WatcherEntry> = {
            let mut list = self.watchers.lock().unwrap();
            let mut kept = Vec::with_capacity(list.len());
            let mut gone = Vec::new();
            for entry in list.drain(..) {
                if entry.info.session_id == session_id {
                    gone.push(entry);
                } else {
                    kept.push(entry);
                }
            }
            *list = kept;
            gone
        };
        let count = removed.len();
        for entry in removed {
            let _ = entry.ctrl_tx.send(WatcherControl::Cancelled);
        }
        let alerts_removed = {
            let mut alerts = self.alerts.lock().unwrap();
            let before = alerts.len();
            alerts.retain(|a| a.session_id != session_id);
            before != alerts.len()
        };
        if count > 0 || alerts_removed {
            self.bump_revision();
        }
        count
    }

    /// Cancels and removes all Region Watchers across every session (used on Vault Lock,
    /// `SessionManager::dispose_all()`, and headless server shutdown).
    pub fn clear_all(&self) {
        let removed: Vec<WatcherEntry> = {
            let mut list = self.watchers.lock().unwrap();
            list.drain(..).collect()
        };
        for entry in &removed {
            let _ = entry.ctrl_tx.send(WatcherControl::Cancelled);
        }
        let had_alerts = {
            let mut alerts = self.alerts.lock().unwrap();
            let had = !alerts.is_empty();
            alerts.clear();
            had
        };
        if !removed.is_empty() || had_alerts {
            self.bump_revision();
        }
    }

    fn get_watcher_config(
        &self,
        watcher_id: &str,
    ) -> Option<(RegionWatcherInfo, HashMap<String, String>)> {
        self.watchers
            .lock()
            .unwrap()
            .iter()
            .find(|e| e.info.id == watcher_id)
            .map(|e| (e.info.clone(), e.playbook_params.clone()))
    }

    fn update_watcher_state<F>(&self, watcher_id: &str, f: F) -> Option<RegionWatcherInfo>
    where
        F: FnOnce(&mut RegionWatcherInfo),
    {
        let mut list = self.watchers.lock().unwrap();
        let entry = list.iter_mut().find(|e| e.info.id == watcher_id)?;
        let before = entry.info.clone();
        f(&mut entry.info);
        // Avoid bumping GPUI revision (causing full Workbench repaints every poll) when ONLY
        // `last_checked_at` changed while all UI-visible fields stayed identical!
        let mut before_vis = before;
        before_vis.last_checked_at = entry.info.last_checked_at.clone();
        let visually_changed = entry.info != before_vis;
        let updated = entry.info.clone();
        drop(list);
        if visually_changed {
            self.bump_revision();
        }
        Some(updated)
    }

    fn record_trigger(
        &self,
        watcher_id: &str,
        summary: String,
        ocr_snippet: Option<String>,
        diff_ratio: Option<f64>,
        playbook_triggered: Option<String>,
    ) -> Option<(RegionWatcherInfo, RegionWatcherAlert)> {
        let now = Utc::now().to_rfc3339();
        let (updated, alert) = {
            let mut list = self.watchers.lock().unwrap();
            let entry = list.iter_mut().find(|e| e.info.id == watcher_id)?;
            // Fail closed: never record a trigger or spawn a Playbook if the watcher was paused
            // or already triggered while an off-thread `spawn_blocking` diff/OCR was in flight.
            if entry.info.status != RegionWatcherStatus::Armed {
                return None;
            }
            entry.info.trigger_count = entry.info.trigger_count.saturating_add(1);
            entry.info.last_triggered_at = Some(now.clone());
            entry.info.last_checked_at = Some(now.clone());
            entry.info.last_diff_ratio = diff_ratio;
            if let Some(ref snip) = ocr_snippet {
                entry.info.last_ocr_snippet = Some(snip.clone());
            }
            entry.info.last_error = None;
            if !entry.info.repeating {
                entry.info.status = RegionWatcherStatus::Triggered;
                let _ = entry.ctrl_tx.send(WatcherControl::Paused);
            }
            let alert = RegionWatcherAlert {
                alert_id: format!("alert-{}", &uuid::Uuid::new_v4().to_string()[..8]),
                watcher_id: entry.info.id.clone(),
                watcher_name: entry.info.name.clone(),
                session_id: entry.info.session_id.clone(),
                host_id: entry.info.host_id.clone(),
                host_name: entry.info.host_name.clone(),
                summary,
                ocr_snippet,
                diff_ratio,
                playbook_triggered,
                notify_toast: entry.info.notify_toast,
                timestamp: now,
            };
            (entry.info.clone(), alert)
        };
        {
            let mut alerts = self.alerts.lock().unwrap();
            alerts.insert(0, alert.clone());
            if alerts.len() > MAX_RECENT_ALERTS {
                alerts.truncate(MAX_RECENT_ALERTS);
            }
        }
        self.bump_revision();
        Some((updated, alert))
    }

    fn remove_by_id_if_present(&self, watcher_id: &str) {
        let mut list = self.watchers.lock().unwrap();
        if let Some(pos) = list.iter().position(|e| e.info.id == watcher_id) {
            list.remove(pos);
            drop(list);
            self.bump_revision();
        }
    }
}

impl Default for RegionWatcherManager {
    fn default() -> Self {
        Self::new()
    }
}

pub static REGION_WATCHER_MANAGER: LazyLock<RegionWatcherManager> =
    LazyLock::new(RegionWatcherManager::new);

fn resolve_watcher_region(
    session: &DesktopSession,
    region: Option<ScreenRegion>,
    region_name: Option<&str>,
    desktop_w: u32,
    desktop_h: u32,
) -> Result<(ScreenRegion, Option<String>), RegionWatcherError> {
    if let Some(r) = region {
        let norm = normalize_region(
            PartialRegion {
                x: f64::from(r.x),
                y: f64::from(r.y),
                width: f64::from(r.width),
                height: f64::from(r.height),
            },
            desktop_w,
            desktop_h,
        )
        .map_err(RegionWatcherError::Invalid)?;
        let clean_name = region_name
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        return Ok((norm, clean_name));
    }
    if let Some(name) = region_name.map(str::trim).filter(|s| !s.is_empty()) {
        let saved = CONFIG_STORE
            .get_host(&session.host.id)
            .and_then(|h| h.saved_regions)
            .unwrap_or_default();
        let needle = name.to_lowercase();
        let matched = saved
            .into_iter()
            .find(|r| r.name.to_lowercase() == needle)
            .ok_or_else(|| {
                RegionWatcherError::NotFound(format!("Saved region not found: \"{name}\""))
            })?;
        let norm = normalize_region(
            PartialRegion {
                x: f64::from(matched.x),
                y: f64::from(matched.y),
                width: f64::from(matched.width),
                height: f64::from(matched.height),
            },
            desktop_w,
            desktop_h,
        )
        .map_err(RegionWatcherError::Invalid)?;
        return Ok((norm, Some(matched.name)));
    }
    Err(RegionWatcherError::Invalid(
        "Provide either a screen region ({ x, y, width, height }) or a saved regionName.".into(),
    ))
}

fn sanitize_and_validate_trigger(
    trigger: RegionWatcherTrigger,
) -> Result<RegionWatcherTrigger, RegionWatcherError> {
    match trigger {
        RegionWatcherTrigger::VisualSettle {
            quiet_ms,
            change_threshold,
            require_change_first,
        } => {
            let threshold = validate_change_threshold(change_threshold)?;
            Ok(RegionWatcherTrigger::VisualSettle {
                quiet_ms: quiet_ms.clamp(MIN_QUIET_MS, MAX_QUIET_MS),
                change_threshold: threshold,
                require_change_first,
            })
        }
        RegionWatcherTrigger::VisualChange { change_threshold } => {
            let threshold = validate_change_threshold(change_threshold)?;
            Ok(RegionWatcherTrigger::VisualChange {
                change_threshold: threshold,
            })
        }
        RegionWatcherTrigger::OcrMatch {
            pattern,
            match_mode,
            case_sensitive,
            invert,
        } => {
            let clean = pattern.trim().to_string();
            if clean.is_empty() {
                return Err(RegionWatcherError::Invalid(
                    "OCR pattern cannot be empty.".into(),
                ));
            }
            if clean.chars().count() > MAX_OCR_PATTERN_CHARS {
                return Err(RegionWatcherError::Invalid(format!(
                    "OCR pattern must be at most {MAX_OCR_PATTERN_CHARS} characters."
                )));
            }
            if match_mode == OcrMatchMode::Wildcard
                && !clean.split('|').any(|part| !part.trim().is_empty())
            {
                return Err(RegionWatcherError::Invalid(
                    "OCR wildcard pattern must include at least one non-empty branch.".into(),
                ));
            }
            Ok(RegionWatcherTrigger::OcrMatch {
                pattern: clean,
                match_mode,
                case_sensitive,
                invert,
            })
        }
    }
}

fn validate_change_threshold(raw: Option<f64>) -> Result<Option<f64>, RegionWatcherError> {
    let Some(val) = raw else {
        return Ok(None);
    };
    if !val.is_finite() || val <= 0.0 || val > 1.0 {
        return Err(RegionWatcherError::Invalid(
            "changeThreshold must be a finite ratio in (0.0, 1.0].".into(),
        ));
    }
    Ok(Some(val))
}

/// Pure-Rust linear-time OCR pattern matcher supporting `Contains`, `Exact`, and `Wildcard`
/// (`*` = 0+ chars, `?` = any 1 char, `|` = OR-alternation) with `case_sensitive` and `invert`.
/// Guaranteed O(N × M) worst-case time with zero recursion and zero regex dependencies.
pub fn match_ocr_pattern(
    text: &str,
    pattern: &str,
    mode: OcrMatchMode,
    case_sensitive: bool,
    invert: bool,
) -> bool {
    let raw_pat = pattern.trim();
    if raw_pat.is_empty() {
        return false;
    }

    let hay = if case_sensitive {
        text.to_string()
    } else {
        text.to_lowercase()
    };
    let pat = if case_sensitive {
        raw_pat.to_string()
    } else {
        raw_pat.to_lowercase()
    };

    let matched = match mode {
        OcrMatchMode::Contains => hay.contains(&pat),
        OcrMatchMode::Exact => {
            let trimmed_pat = pat.trim();
            hay.trim() == trimmed_pat || hay.lines().any(|line| line.trim() == trimmed_pat)
        }
        OcrMatchMode::Wildcard => {
            let branches: Vec<&str> = pat
                .split('|')
                .map(str::trim)
                .filter(|alt| !alt.is_empty())
                .collect();
            if branches.is_empty() {
                return false;
            }
            branches.into_iter().any(|alt| {
                wildcard_match_str(&hay, alt)
                    || hay.lines().any(|line| wildcard_match_str(line.trim(), alt))
            })
        }
    };

    if invert { !matched } else { matched }
}

/// Two-pointer iterative glob matcher (`*` and `?`) operating on Unicode scalar values in
/// O(text.len() × pattern.len()) worst-case time and O(text.len() + pattern.len()) space.
fn wildcard_match_str(text: &str, pattern: &str) -> bool {
    let t: Vec<char> = text.chars().collect();
    let p: Vec<char> = pattern.chars().collect();
    let (mut ti, mut pi) = (0usize, 0usize);
    let mut star_pi: Option<usize> = None;
    let mut star_ti: usize = 0;

    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            ti += 1;
            pi += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_pi = Some(pi);
            star_ti = ti;
            pi += 1;
        } else if let Some(sp) = star_pi {
            pi = sp + 1;
            star_ti += 1;
            ti = star_ti;
        } else {
            return false;
        }
    }

    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

fn truncate_snippet(text: &str, max_chars: usize) -> String {
    let collapsed = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
    let mut out: String = collapsed.chars().take(max_chars).collect();
    if collapsed.chars().count() > max_chars {
        out.push('…');
    }
    out
}

async fn run_region_watcher_task(
    watcher_id: String,
    weak_sess: Weak<DesktopSession>,
    mut ctrl_rx: watch::Receiver<WatcherControl>,
) {
    let Some((initial_cfg, playbook_params)) = REGION_WATCHER_MANAGER.get_watcher_config(&watcher_id)
    else {
        return;
    };
    let poll_interval = Duration::from_millis(initial_cfg.poll_interval_ms);
    let cooldown = Duration::from_millis(initial_cfg.cooldown_ms);
    let region = initial_cfg.region;
    let trigger = initial_cfg.trigger.clone();
    let repeating = initial_cfg.repeating;
    let trigger_playbook_id = initial_cfg.trigger_playbook_id.clone();

    let mut last_generation = 0u64;
    let mut last_seen_frame: Option<(u64, usize)> = None;
    let mut prev_sample: Option<FrameSample> = None;
    let mut saw_change = false;
    let mut last_change_at: Option<Instant> = None;
    let mut last_triggered_at: Option<Instant> = None;
    let mut last_ocr_checked_frame: Option<(u64, usize)> = None;

    let mut frame_rx = match weak_sess.upgrade() {
        Some(sess) if !sess.is_disposed() => sess.subscribe_frames(),
        _ => {
            REGION_WATCHER_MANAGER.remove_by_id_if_present(&watcher_id);
            return;
        }
    };

    let still_armed_gen = |rx: &watch::Receiver<WatcherControl>, expected_gen: u64| -> bool {
        matches!(*rx.borrow(), WatcherControl::Armed { generation } if generation == expected_gen)
    };

    loop {
        if CONFIG_STORE.is_vault_locked() {
            REGION_WATCHER_MANAGER.remove_by_id_if_present(&watcher_id);
            return;
        }

        let ctrl = *ctrl_rx.borrow_and_update();
        match ctrl {
            WatcherControl::Cancelled => return,
            WatcherControl::Paused => {
                // Release RGBA baseline sample immediately while paused/triggered (frees up to 33 MiB on 4K)
                prev_sample = None;
                last_seen_frame = None;
                if ctrl_rx.changed().await.is_err() {
                    return;
                }
                continue;
            }
            WatcherControl::Armed { generation } => {
                if generation != last_generation {
                    last_generation = generation;
                    last_seen_frame = None;
                    prev_sample = None;
                    saw_change = false;
                    last_change_at = None;
                    last_ocr_checked_frame = None;
                }
            }
        }

        let Some(session) = weak_sess.upgrade() else {
            REGION_WATCHER_MANAGER.remove_by_id_if_present(&watcher_id);
            return;
        };
        if session.is_disposed() {
            REGION_WATCHER_MANAGER.remove_by_id_if_present(&watcher_id);
            return;
        }

        let frame = frame_rx.borrow_and_update().clone();
        let (dw, dh) = session.dimensions();
        // Skip `seq == 0` 1×1 black placeholder frames on connecting sessions (matches GPUI frame watcher)
        if frame.seq > 0 && frame.width > 0 && frame.height > 0 && !frame.data.is_empty() {
            let frame_key = (frame.seq, Arc::as_ptr(&frame) as usize);
            let seq_changed = last_seen_frame != Some(frame_key);
            let now = Instant::now();

            match &trigger {
                RegionWatcherTrigger::VisualChange { change_threshold } => {
                    if seq_changed {
                        let threshold_ratio =
                            change_threshold.unwrap_or(DEFAULT_CHANGE_THRESHOLD_RATIO);
                        let prev = prev_sample.clone();
                        let frame_c = frame.clone();
                        let eval = tokio::task::spawn_blocking(move || {
                            let cur = extract_region_sample_from_rgba(&frame_c, dw, dh, region);
                            let diff = prev.as_ref().map(|p| {
                                let opts = FrameDiffOptions {
                                    min_change_percent: (threshold_ratio * 100.0).max(0.01),
                                    min_changed_pixels: 8,
                                    ignore_caret: true,
                                    ..FrameDiffOptions::default()
                                };
                                compare_frame_samples(p, &cur, &opts)
                            });
                            (cur, diff)
                        })
                        .await;

                        if !still_armed_gen(&ctrl_rx, last_generation)
                            || CONFIG_STORE.is_vault_locked()
                            || session.is_disposed()
                        {
                            continue;
                        }

                        if let Ok((cur_sample, maybe_diff)) = eval {
                            last_seen_frame = Some(frame_key);
                            prev_sample = Some(cur_sample);
                            if let Some(metrics) = maybe_diff {
                                let ratio = (metrics.changed_percent / 100.0).clamp(0.0, 1.0);
                                REGION_WATCHER_MANAGER.update_watcher_state(&watcher_id, |w| {
                                    w.last_checked_at = Some(Utc::now().to_rfc3339());
                                    w.last_diff_ratio = Some(ratio);
                                });
                                if metrics.significant && cooldown_elapsed(last_triggered_at, cooldown, repeating) {
                                    last_triggered_at = Some(now);
                                    let pct_str = format!("{:.1}%", metrics.changed_percent);
                                    fire_watcher_trigger(
                                        &session,
                                        &watcher_id,
                                        &ctrl_rx,
                                        format!("Visual change detected ({pct_str} changed)"),
                                        None,
                                        Some(ratio),
                                        trigger_playbook_id.as_deref(),
                                        &playbook_params,
                                    );
                                }
                            } else {
                                REGION_WATCHER_MANAGER.update_watcher_state(&watcher_id, |w| {
                                    w.last_checked_at = Some(Utc::now().to_rfc3339());
                                    w.last_diff_ratio = Some(0.0);
                                });
                            }
                        }
                    }
                }
                RegionWatcherTrigger::VisualSettle {
                    quiet_ms,
                    change_threshold,
                    require_change_first,
                } => {
                    let quiet_dur = Duration::from_millis(*quiet_ms);
                    if seq_changed {
                        let threshold_ratio =
                            change_threshold.unwrap_or(DEFAULT_CHANGE_THRESHOLD_RATIO);
                        let prev = prev_sample.clone();
                        let frame_c = frame.clone();
                        let eval = tokio::task::spawn_blocking(move || {
                            let cur = extract_region_sample_from_rgba(&frame_c, dw, dh, region);
                            let diff = prev.as_ref().map(|p| {
                                let opts = FrameDiffOptions {
                                    min_change_percent: (threshold_ratio * 100.0).max(0.01),
                                    min_changed_pixels: 8,
                                    ignore_caret: true,
                                    ..FrameDiffOptions::default()
                                };
                                compare_frame_samples(p, &cur, &opts)
                            });
                            (cur, diff)
                        })
                        .await;

                        if !still_armed_gen(&ctrl_rx, last_generation)
                            || CONFIG_STORE.is_vault_locked()
                            || session.is_disposed()
                        {
                            continue;
                        }

                        if let Ok((cur_sample, maybe_diff)) = eval {
                            last_seen_frame = Some(frame_key);
                            prev_sample = Some(cur_sample);
                            match maybe_diff {
                                None => {
                                    if !require_change_first && last_change_at.is_none() {
                                        last_change_at = Some(now);
                                    }
                                    REGION_WATCHER_MANAGER.update_watcher_state(&watcher_id, |w| {
                                        w.last_checked_at = Some(Utc::now().to_rfc3339());
                                        w.last_diff_ratio = Some(0.0);
                                    });
                                }
                                Some(metrics) => {
                                    let ratio = (metrics.changed_percent / 100.0).clamp(0.0, 1.0);
                                    REGION_WATCHER_MANAGER.update_watcher_state(&watcher_id, |w| {
                                        w.last_checked_at = Some(Utc::now().to_rfc3339());
                                        w.last_diff_ratio = Some(ratio);
                                    });
                                    if metrics.significant {
                                        saw_change = true;
                                        last_change_at = Some(now);
                                    }
                                }
                            }
                        }
                    }

                    let ready_to_settle = (!require_change_first || saw_change)
                        && last_change_at.is_some_and(|t| now.duration_since(t) >= quiet_dur);
                    if ready_to_settle && cooldown_elapsed(last_triggered_at, cooldown, repeating) {
                        last_triggered_at = Some(now);
                        saw_change = false;
                        last_change_at = if *require_change_first {
                            None
                        } else {
                            Some(now)
                        };
                        let secs = (*quiet_ms as f64) / 1000.0;
                        fire_watcher_trigger(
                            &session,
                            &watcher_id,
                            &ctrl_rx,
                            format!("Region settled cleanly ({secs:.1}s quiet)"),
                            None,
                            Some(0.0),
                            trigger_playbook_id.as_deref(),
                            &playbook_params,
                        );
                    }
                }
                RegionWatcherTrigger::OcrMatch {
                    pattern,
                    match_mode,
                    case_sensitive,
                    invert,
                } => {
                    let mut should_run_ocr = last_ocr_checked_frame.is_none();
                    if seq_changed {
                        let prev = prev_sample.clone();
                        let frame_c = frame.clone();
                        let eval = tokio::task::spawn_blocking(move || {
                            let cur = extract_region_sample_from_rgba(&frame_c, dw, dh, region);
                            let changed = match prev.as_ref() {
                                None => true,
                                Some(p) => {
                                    let opts = FrameDiffOptions {
                                        min_change_percent: 0.05,
                                        min_changed_pixels: 4,
                                        ignore_caret: true,
                                        ..FrameDiffOptions::default()
                                    };
                                    compare_frame_samples(p, &cur, &opts).significant
                                }
                            };
                            (cur, changed)
                        })
                        .await;

                        if !still_armed_gen(&ctrl_rx, last_generation)
                            || CONFIG_STORE.is_vault_locked()
                            || session.is_disposed()
                        {
                            continue;
                        }

                        if let Ok((cur_sample, changed)) = eval {
                            last_seen_frame = Some(frame_key);
                            prev_sample = Some(cur_sample);
                            if changed {
                                should_run_ocr = true;
                            }
                        }
                    }

                    if should_run_ocr {
                        let frame_c = frame.clone();
                        let ocr_res = tokio::task::spawn_blocking(move || {
                            run_local_windows_ocr(&frame_c, Some(region), false)
                        })
                        .await;

                        if !still_armed_gen(&ctrl_rx, last_generation)
                            || CONFIG_STORE.is_vault_locked()
                            || session.is_disposed()
                        {
                            continue;
                        }

                        last_ocr_checked_frame = Some(frame_key);
                        match ocr_res {
                            Ok(Ok(out)) => {
                                let joined = out
                                    .lines
                                    .iter()
                                    .map(|l| l.text.as_str())
                                    .collect::<Vec<_>>()
                                    .join("\n");
                                let snippet = truncate_snippet(&joined, 200);
                                REGION_WATCHER_MANAGER.update_watcher_state(&watcher_id, |w| {
                                    w.last_checked_at = Some(Utc::now().to_rfc3339());
                                    w.last_ocr_snippet = Some(snippet.clone());
                                    w.last_error = None;
                                });
                                if match_ocr_pattern(
                                    &joined,
                                    pattern,
                                    *match_mode,
                                    *case_sensitive,
                                    *invert,
                                ) && cooldown_elapsed(last_triggered_at, cooldown, repeating)
                                {
                                    last_triggered_at = Some(now);
                                    let verb = if *invert {
                                        "OCR pattern disappeared"
                                    } else {
                                        "OCR matched"
                                    };
                                    fire_watcher_trigger(
                                        &session,
                                        &watcher_id,
                                        &ctrl_rx,
                                        format!("{verb}: \"{pattern}\""),
                                        Some(snippet),
                                        None,
                                        trigger_playbook_id.as_deref(),
                                        &playbook_params,
                                    );
                                }
                            }
                            Ok(Err(err)) => {
                                REGION_WATCHER_MANAGER.update_watcher_state(&watcher_id, |w| {
                                    w.last_checked_at = Some(Utc::now().to_rfc3339());
                                    w.last_error = Some(err.chars().take(180).collect());
                                });
                            }
                            Err(join_err) => {
                                REGION_WATCHER_MANAGER.update_watcher_state(&watcher_id, |w| {
                                    w.last_error = Some(format!("OCR worker failed: {join_err}"));
                                });
                            }
                        }
                    }
                }
            }
        }

        // Drop strong Arc<DesktopSession> BEFORE sleeping so session teardown is never delayed!
        drop(session);

        tokio::select! {
            _ = tokio::time::sleep(poll_interval) => {}
            res = ctrl_rx.changed() => {
                if res.is_err() {
                    return;
                }
            }
        }
    }
}

fn cooldown_elapsed(last: Option<Instant>, cooldown: Duration, repeating: bool) -> bool {
    if !repeating {
        return true;
    }
    last.is_none_or(|t| t.elapsed() >= cooldown)
}

async fn wait_for_watcher_cancelled(rx: &mut watch::Receiver<WatcherControl>) {
    loop {
        if matches!(*rx.borrow_and_update(), WatcherControl::Cancelled) {
            return;
        }
        if rx.changed().await.is_err() {
            return;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn fire_watcher_trigger(
    session: &Arc<DesktopSession>,
    watcher_id: &str,
    ctrl_rx: &watch::Receiver<WatcherControl>,
    summary: String,
    ocr_snippet: Option<String>,
    diff_ratio: Option<f64>,
    trigger_playbook_id: Option<&str>,
    playbook_params: &HashMap<String, String>,
) {
    // Re-validate bound Playbook eligibility fail-closed BEFORE recording `playbook_triggered`
    let validated_pb = trigger_playbook_id.and_then(|id| {
        if CONFIG_STORE.is_vault_locked() || session.is_disposed() {
            return None;
        }
        let pb = CONFIG_STORE.get_playbook(id)?;
        if pb.params.iter().any(|p| p.secret) {
            return None;
        }
        if let Some(ref scoped_hid) = pb.host_id
            && scoped_hid != &session.host.id
        {
            return None;
        }
        let rendered = render_playbook_for_execution(&pb, playbook_params).ok()?;
        Some((pb.name, rendered))
    });
    let pb_name = validated_pb.as_ref().map(|(n, _)| n.clone());

    let Some((updated_watcher, alert)) = REGION_WATCHER_MANAGER.record_trigger(
        watcher_id,
        summary.clone(),
        ocr_snippet,
        diff_ratio,
        pb_name.clone(),
    ) else {
        return;
    };

    session.broadcast_event(SessionStreamEvent::RegionWatcherUpdate {
        watcher: Box::new(updated_watcher.clone()),
    });
    session.broadcast_event(SessionStreamEvent::RegionWatcherTriggered {
        alert: Box::new(alert.clone()),
    });
    session.broadcast_event(SessionStreamEvent::AgentHud {
        text: format!("Watcher \"{}\": {summary}", updated_watcher.name),
        kind: "info".into(),
        timestamp: Utc::now().timestamp_millis(),
    });

    if let Some((pb_title, rendered)) = validated_pb {
        let sess_c = session.clone();
        let wid_c = watcher_id.to_string();
        let mut cancel_rx = ctrl_rx.clone();
        tokio::spawn(async move {
            // Only abort on `Cancelled` (Vault Lock, watcher deletion, session disposal) — NOT `Paused`,
            // since one-shot watchers transition to `Paused` right before spawning their bound Playbook.
            if matches!(*cancel_rx.borrow_and_update(), WatcherControl::Cancelled)
                || CONFIG_STORE.is_vault_locked()
                || sess_c.is_disposed()
            {
                return;
            }
            let run_err: Option<String> = match rendered {
                RenderedPlaybook::Prompt {
                    prompt,
                    autonomy_mode,
                    max_steps,
                    display_summary,
                } => {
                    // Honor the Playbook's own autonomy_mode / max_steps without escalating!
                    AGENT_RUNNER
                        .start_run(StartAgentRunInput {
                            session_id: sess_c.id.clone(),
                            goal: prompt,
                            display_goal: Some(display_summary),
                            provider: None,
                            autonomy_mode,
                            max_steps,
                            grid_overlay: None,
                            skip_thread: true,
                            ..Default::default()
                        })
                        .err()
                }
                RenderedPlaybook::ActionSequence {
                    steps,
                    pause_before_submit,
                    settle_ms,
                    redact_text_telemetry,
                } => {
                    tokio::select! {
                        biased;
                        _ = wait_for_watcher_cancelled(&mut cancel_rx) => None,
                        seq_res = sess_c.execute_playbook_action_sequence(
                            steps,
                            ActionSource::Api,
                            pause_before_submit,
                            settle_ms,
                            false,
                            redact_text_telemetry,
                        ) => match seq_res {
                            Ok(res) if res.ok || res.paused_before_submit => None,
                            Ok(res) => Some(
                                res.steps
                                    .iter()
                                    .find_map(|s| s.error.clone())
                                    .unwrap_or_else(|| format!("Sequence ended with {:?}", res.status)),
                            ),
                            Err(err) => Some(err),
                        }
                    }
                }
            };
            if let Some(err) = run_err {
                let msg = format!("Auto-triggered playbook \"{pb_title}\" failed: {err}");
                REGION_WATCHER_MANAGER.update_watcher_state(&wid_c, |w| {
                    w.last_error = Some(msg.chars().take(180).collect());
                });
                sess_c.broadcast_event(SessionStreamEvent::AgentHud {
                    text: msg,
                    kind: "warning".into(),
                    timestamp: Utc::now().timestamp_millis(),
                });
            }
        });
    }
}

/// Returns `true` if `pb` can safely be triggered by a Region Watcher on `host_id`
/// (zero `secret: true` parameters and compatible host scope).
pub fn playbook_eligible_for_watcher(pb: &crate::types::Playbook, host_id: &str) -> bool {
    if pb.params.iter().any(|p| p.secret) {
        return false;
    }
    if let Some(ref scoped) = pb.host_id
        && scoped != host_id
    {
        return false;
    }
    // Only require zero un-defaulted required params for quick 1-click UI binding
    !pb.params
        .iter()
        .any(|p| p.required && p.default_value.as_deref().map(str::trim).unwrap_or("").is_empty())
}

/// Helper used by UI/REST to check whether a playbook is a Prompt vs ActionSequence.
pub fn is_sequence_playbook(pb: &crate::types::Playbook) -> bool {
    matches!(pb.kind, PlaybookKind::ActionSequence { .. })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ocr_pattern_matcher_covers_contains_exact_wildcard_or_case_and_invert() {
        let sample = "Compiling versyxdesk-core v0.1.22\nFinished release target(s) in 42.1s\n0 warnings";

        // Contains (case-insensitive & case-sensitive)
        assert!(match_ocr_pattern(sample, "finished release", OcrMatchMode::Contains, false, false));
        assert!(!match_ocr_pattern(sample, "finished release", OcrMatchMode::Contains, true, false));
        assert!(match_ocr_pattern(sample, "Finished release", OcrMatchMode::Contains, true, false));
        assert!(match_ocr_pattern(sample, "FATAL ERROR", OcrMatchMode::Contains, false, true));

        // Exact (whole text or exact trimmed line)
        assert!(match_ocr_pattern(sample, "0 warnings", OcrMatchMode::Exact, false, false));
        assert!(!match_ocr_pattern(sample, "warnings", OcrMatchMode::Exact, false, false));
        assert!(match_ocr_pattern("  Done  ", "done", OcrMatchMode::Exact, false, false));
        assert!(!match_ocr_pattern("  Done  ", "done", OcrMatchMode::Exact, true, false));

        // Wildcard (*, ?, | alternation, invert)
        assert!(match_ocr_pattern(sample, "finished * in ??.?s", OcrMatchMode::Wildcard, false, false));
        assert!(match_ocr_pattern(sample, "error*|failed*|*0 warnings", OcrMatchMode::Wildcard, false, false));
        assert!(!match_ocr_pattern(sample, "error*|failed*", OcrMatchMode::Wildcard, false, false));
        assert!(match_ocr_pattern(sample, "error*|failed*", OcrMatchMode::Wildcard, false, true));

        // Adversarial many-star pattern runs instantaneously (linear-time, no exponential blowup)
        let long_text = "a".repeat(2_000);
        let many_stars = "*a*a*a*a*a*a*a*a*a*a*b";
        assert!(!match_ocr_pattern(&long_text, many_stars, OcrMatchMode::Wildcard, true, false));

        // Empty pattern & empty wildcard branches never match even when invert == true
        assert!(!match_ocr_pattern(sample, "   ", OcrMatchMode::Contains, false, false));
        assert!(!match_ocr_pattern(sample, "   ", OcrMatchMode::Wildcard, false, true));
        assert!(!match_ocr_pattern(sample, " | | ", OcrMatchMode::Wildcard, false, true));

        // Multi-byte Unicode `?` single-codepoint matching & case folding
        assert!(match_ocr_pattern("Über Café 完成", "über café ??", OcrMatchMode::Wildcard, false, false));
        assert!(!match_ocr_pattern("Über Café 完成", "über café ?", OcrMatchMode::Wildcard, false, false));
        assert!(match_ocr_pattern("Status: 🚀OK", "*🚀??", OcrMatchMode::Wildcard, true, false));
    }

    #[test]
    fn playbook_eligibility_and_pause_guard_and_total_cap_work() {
        use crate::types::{Playbook, PlaybookParam};

        let mk_pb = |host_id: Option<&str>, params: Vec<PlaybookParam>| Playbook {
            id: "pb-test".into(),
            name: "PB".into(),
            description: None,
            host_id: host_id.map(str::to_string),
            tags: vec![],
            params,
            kind: PlaybookKind::Prompt {
                prompt: "hi".into(),
                autonomy_mode: None,
                max_steps: None,
            },
            builtin: false,
            created_at: String::new(),
            updated_at: String::new(),
        };

        assert!(playbook_eligible_for_watcher(&mk_pb(None, vec![]), "host-a"));
        assert!(playbook_eligible_for_watcher(&mk_pb(Some("host-a"), vec![]), "host-a"));
        assert!(!playbook_eligible_for_watcher(&mk_pb(Some("host-b"), vec![]), "host-a"));
        assert!(!playbook_eligible_for_watcher(
            &mk_pb(
                None,
                vec![PlaybookParam {
                    name: "tok".into(),
                    label: None,
                    description: None,
                    default_value: None,
                    required: true,
                    secret: true,
                }]
            ),
            "host-a"
        ));
        assert!(!playbook_eligible_for_watcher(
            &mk_pb(
                None,
                vec![PlaybookParam {
                    name: "target".into(),
                    label: None,
                    description: None,
                    default_value: None,
                    required: true,
                    secret: false,
                }]
            ),
            "host-a"
        ));

        // Paused watcher refuses record_trigger (pause-vs-spawn_blocking race defense)
        let mgr = RegionWatcherManager::new();
        let (tx, _rx) = watch::channel(WatcherControl::Paused);
        mgr.watchers.lock().unwrap().push(WatcherEntry {
            info: RegionWatcherInfo {
                id: "w-paused".into(),
                session_id: "s-1".into(),
                host_id: "h-1".into(),
                host_name: "Host 1".into(),
                name: "Paused".into(),
                region: ScreenRegion { x: 0, y: 0, width: 10, height: 10 },
                region_name: None,
                trigger: RegionWatcherTrigger::VisualChange { change_threshold: None },
                poll_interval_ms: 1000,
                cooldown_ms: 10_000,
                repeating: false,
                notify_toast: false,
                trigger_playbook_id: None,
                status: RegionWatcherStatus::Paused,
                trigger_count: 0,
                created_at: Utc::now().to_rfc3339(),
                last_checked_at: None,
                last_triggered_at: None,
                last_diff_ratio: None,
                last_ocr_snippet: None,
                last_error: None,
            },
            playbook_params: HashMap::new(),
            ctrl_tx: tx,
            generation: 1,
        });
        assert!(
            mgr.record_trigger("w-paused", "should not fire".into(), None, None, None)
                .is_none()
        );

        // `last_checked_at`-only updates do NOT bump revision
        let rev_before = mgr.revision();
        mgr.update_watcher_state("w-paused", |w| {
            w.last_checked_at = Some(Utc::now().to_rfc3339());
        });
        assert_eq!(mgr.revision(), rev_before);

        // `clear_all()` removes all watchers and alerts cleanly
        mgr.clear_all();
        assert!(mgr.list_all_watchers().is_empty());
        assert!(mgr.list_recent_alerts().is_empty());
    }

    #[test]
    fn sanitize_trigger_rejects_bad_threshold_and_empty_ocr_pattern() {
        assert!(sanitize_and_validate_trigger(RegionWatcherTrigger::VisualChange {
            change_threshold: Some(0.0),
        })
        .is_err());
        assert!(sanitize_and_validate_trigger(RegionWatcherTrigger::VisualChange {
            change_threshold: Some(1.5),
        })
        .is_err());
        assert!(sanitize_and_validate_trigger(RegionWatcherTrigger::VisualChange {
            change_threshold: Some(f64::NAN),
        })
        .is_err());
        assert!(sanitize_and_validate_trigger(RegionWatcherTrigger::OcrMatch {
            pattern: "   ".into(),
            match_mode: OcrMatchMode::Contains,
            case_sensitive: false,
            invert: false,
        })
        .is_err());
        assert!(sanitize_and_validate_trigger(RegionWatcherTrigger::OcrMatch {
            pattern: " | | ".into(),
            match_mode: OcrMatchMode::Wildcard,
            case_sensitive: false,
            invert: false,
        })
        .is_err());
    }

    #[tokio::test]
    async fn watcher_cancel_signal_ignores_paused_and_sequence_fails_closed_on_disposal() {
        // 1. One-shot watcher pausing does NOT trip wait_for_watcher_cancelled; Cancelled does.
        let (tx, mut rx) = watch::channel(WatcherControl::Armed { generation: 1 });
        let _ = tx.send(WatcherControl::Paused);
        let paused_timed_out = tokio::time::timeout(
            Duration::from_millis(25),
            wait_for_watcher_cancelled(&mut rx),
        )
        .await;
        assert!(paused_timed_out.is_err(), "Paused must not cancel bound Playbook");

        let _ = tx.send(WatcherControl::Cancelled);
        let cancelled_res = tokio::time::timeout(
            Duration::from_millis(100),
            wait_for_watcher_cancelled(&mut rx),
        )
        .await;
        assert!(cancelled_res.is_ok(), "Cancelled must immediately abort bound Playbook");

        // 2. ActionSequence fails closed immediately on a disposed session with remaining steps Skipped.
        let host = CONFIG_STORE
            .get_host(crate::store::config::SANDBOX_HOST_ID)
            .expect("sandbox host config");
        let sess = DesktopSession::new(host, None, None);
        sess.dispose();
        let make_click = |x: i32, y: i32| {
            let mut m = HashMap::new();
            m.insert("x".into(), serde_json::json!(x));
            m.insert("y".into(), serde_json::json!(y));
            crate::types::ActionSequenceStepInput {
                action: "click".into(),
                tool: None,
                args: Some(m),
                arguments: None,
                delay_after_ms: Some(10),
                extra: Default::default(),
            }
        };
        let steps = vec![make_click(10, 10), make_click(20, 20)];
        let res = sess
            .execute_playbook_action_sequence(
                steps,
                ActionSource::Api,
                false,
                Some(0),
                false,
                false,
            )
            .await
            .expect("returns structured error sequence");
        assert!(!res.ok);
        assert_eq!(res.steps.len(), 2);
        assert_eq!(res.steps[0].status, crate::types::SequenceStepStatus::Error);
        assert_eq!(res.steps[0].error.as_deref(), Some("Session disposed"));
        assert_eq!(res.steps[1].status, crate::types::SequenceStepStatus::Skipped);
    }
}
