use crate::capture::{EnumeratedMonitor, enumerate_monitors};
use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant};
use versyxdesk_core::desktop::native_proto::{
    DISPLAY_MODE_CONFIRM_TIMEOUT_SECS, DisplayModeEntry, DisplayModeErrorCode,
    DisplayModeResponsePayload, HeadlessDisplayStatus, MAX_DISPLAY_MODES_PER_RESPONSE,
    SUPPORTED_DPI_SCALE_PRESETS,
};

/// Windows' DisplayConfig discrete DPI scale percentages (100%..=500%).
/// Used both for DisplayConfig queries/restores (so 4K HiDPI hosts at 225%/250%/300% always
/// restore cleanly) while inbound `ApplyMode` requests remain bounded by `SUPPORTED_DPI_SCALE_PRESETS`.
pub(crate) const DPI_SCALE_VALUES: [u32; 12] = [
    100, 125, 150, 175, 200, 225, 250, 300, 350, 400, 450, 500,
];

/// Standard resolutions prioritized when a monitor reports more than `MAX_DISPLAY_MODES_PER_RESPONSE`
/// discrete modes so common 16:9 / 16:10 / ultrawide targets are never truncated away.
const PRIORITY_RESOLUTIONS: [(u32, u32); 15] = [
    (3840, 2160),
    (3440, 1440),
    (2560, 1600),
    (2560, 1440),
    (2560, 1080),
    (1920, 1200),
    (1920, 1080),
    (1680, 1050),
    (1600, 900),
    (1440, 900),
    (1366, 768),
    (1280, 800),
    (1280, 720),
    (1024, 768),
    (800, 600),
];

/// Classifies a Windows display adapter description / hardware ID as a known Indirect / Virtual
/// Display Driver (VDD). Returns `None` for physical GPUs and generic OS basic/remote adapters.
pub fn classify_vdd_adapter_name(adapter_string: &str, device_id: &str) -> Option<&'static str> {
    let name = adapter_string.trim().to_ascii_lowercase();
    let id = device_id.trim().to_ascii_lowercase();
    if name.is_empty() && id.is_empty() {
        return None;
    }

    // Never classify Microsoft's built-in Basic / RDP display adapters as a headless VDD.
    if name.contains("microsoft basic display")
        || name.contains("microsoft remote display")
        || name.contains("microsoft hyper-v video")
    {
        return None;
    }

    if name.contains("parsec virtual display")
        || name.contains("parsec vdd")
        || id.contains("parsec\\vdd")
        || id.contains("root\\parsec")
    {
        return Some("Parsec Virtual Display");
    }

    if name.contains("virtual display driver")
        || name.contains("vdd by mtt")
        || name.contains("iddsampledriver")
        || name.contains("mttvdd")
        || name.contains("mikethetech")
        || id.contains("mttvdd")
        || id.contains("mtt\\")
        || id.contains("root\\vdd")
        || id.contains("iddsampledriver")
    {
        return Some("Virtual Display Driver (VDD)");
    }

    if name.contains("amyuni")
        || name.contains("spacedesk")
        || name.contains("luminon")
        || name.contains("sudovda")
        || (name.contains("sudo") && name.contains("virtual"))
        || id.contains("sudovda")
        || (name.contains("rustdesk") && name.contains("virtual"))
        || name.contains("virtual monitor")
    {
        return Some("Virtual Display Adapter");
    }

    if name.contains("indirect display")
        || (name.contains("umdf") && name.contains("display"))
        || id.contains("root\\idd")
        || id.contains("iddcx")
    {
        return Some("Indirect Display Driver");
    }

    None
}

/// Returns `true` when an adapter name looks like Microsoft's software fallback or remote adapter
/// rather than a physical GPU output.
fn is_non_physical_fallback_adapter(adapter_string: &str) -> bool {
    let lower = adapter_string.trim().to_ascii_lowercase();
    lower.contains("microsoft basic display")
        || lower.contains("microsoft remote display")
        || lower.contains("microsoft basic render")
}

/// Deduplicates, filters, prioritizes, and sorts discrete display modes for wire transport.
/// Deduplicates by `(width, height)` keeping the highest valid refresh rate, preserves `current`
/// when valid, prioritizes common resolutions if more than `MAX_DISPLAY_MODES_PER_RESPONSE` exist,
/// and sorts descending by pixel count.
pub fn normalize_display_modes(
    raw: &[DisplayModeEntry],
    current: Option<DisplayModeEntry>,
) -> Vec<DisplayModeEntry> {
    let mut best_by_dims: HashMap<(u32, u32), u32> = HashMap::new();
    for &mode in raw {
        if !mode.is_valid() {
            continue;
        }
        best_by_dims
            .entry((mode.width, mode.height))
            .and_modify(|hz| {
                if mode.refresh_hz > *hz {
                    *hz = mode.refresh_hz;
                }
            })
            .or_insert(mode.refresh_hz);
    }
    if let Some(cur) = current
        && cur.is_valid()
    {
        best_by_dims
            .entry((cur.width, cur.height))
            .and_modify(|hz| {
                if cur.refresh_hz > *hz {
                    *hz = cur.refresh_hz;
                }
            })
            .or_insert(cur.refresh_hz);
    }

    let mut all: Vec<DisplayModeEntry> = best_by_dims
        .into_iter()
        .map(|((width, height), refresh_hz)| DisplayModeEntry {
            width,
            height,
            refresh_hz,
        })
        .collect();

    let sort_desc = |list: &mut Vec<DisplayModeEntry>| {
        list.sort_by(|a, b| {
            let pa = u64::from(a.width) * u64::from(a.height);
            let pb = u64::from(b.width) * u64::from(b.height);
            pb.cmp(&pa)
                .then_with(|| b.width.cmp(&a.width))
                .then_with(|| b.height.cmp(&a.height))
                .then_with(|| b.refresh_hz.cmp(&a.refresh_hz))
        });
    };

    sort_desc(&mut all);
    if all.len() <= MAX_DISPLAY_MODES_PER_RESPONSE {
        return all;
    }

    let mut selected: Vec<DisplayModeEntry> = Vec::with_capacity(MAX_DISPLAY_MODES_PER_RESPONSE);
    let mut push_if_absent = |entry: DisplayModeEntry| {
        if selected.len() < MAX_DISPLAY_MODES_PER_RESPONSE
            && !selected
                .iter()
                .any(|m| m.width == entry.width && m.height == entry.height)
        {
            selected.push(entry);
        }
    };

    if let Some(cur) = current
        && let Some(&found) = all
            .iter()
            .find(|m| m.width == cur.width && m.height == cur.height)
    {
        push_if_absent(found);
    }
    for &(pw, ph) in &PRIORITY_RESOLUTIONS {
        if let Some(&found) = all.iter().find(|m| m.width == pw && m.height == ph) {
            push_if_absent(found);
        }
    }
    for entry in all {
        push_if_absent(entry);
    }
    sort_desc(&mut selected);
    selected
}

fn canonical_device_key(device_name: &str) -> String {
    device_name.trim().to_ascii_uppercase()
}

/// True pre-session display settings captured before the first resize of a monitor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonitorBaseline {
    pub device_name: String,
    pub monitor_index: u32,
    pub mode: DisplayModeEntry,
    pub dpi_scale_pct: Option<u32>,
    pub auto_restore_on_disconnect: bool,
}

/// Unconfirmed display mode awaiting a 15-second `ConfirmMode` acknowledgement from the operator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingConfirmation {
    pub device_name: String,
    pub monitor_index: u32,
    pub generation: u64,
    /// Last confirmed mode (or pre-session baseline if this was the first resize).
    pub revert_mode: DisplayModeEntry,
    pub revert_dpi_scale_pct: Option<u32>,
    /// True when this pending change originally created the monitor's baseline entry.
    pub created_baseline: bool,
    /// Desired `auto_restore_on_disconnect` preference committed to `MonitorBaseline` on `confirm()`.
    pub pending_auto_restore: bool,
}

/// Target settings to restore when the last client disconnects or the host shuts down.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisconnectRestoreTarget {
    pub device_name: String,
    pub monitor_index: u32,
    pub mode: DisplayModeEntry,
    pub dpi_scale_pct: Option<u32>,
}

/// Pure-Rust state machine tracking pre-session display baselines, chained resizes, 15-second
/// rollback generations, and guaranteed auto-restore targets on disconnect/shutdown.
#[derive(Debug, Default)]
pub struct DisplayResizeTracker {
    baselines: HashMap<String, MonitorBaseline>,
    pending: HashMap<String, PendingConfirmation>,
    next_gen: u64,
}

impl DisplayResizeTracker {
    pub fn is_modified(&self, device_name: &str) -> bool {
        self.baselines.contains_key(&canonical_device_key(device_name))
    }

    pub fn is_awaiting_confirm(&self, device_name: &str) -> bool {
        self.pending.contains_key(&canonical_device_key(device_name))
    }

    pub fn has_any_modified(&self) -> bool {
        !self.baselines.is_empty()
    }

    pub fn has_any_awaiting_confirm(&self) -> bool {
        !self.pending.is_empty()
    }

    #[cfg(test)]
    pub fn baseline_for(&self, device_name: &str) -> Option<&MonitorBaseline> {
        self.baselines.get(&canonical_device_key(device_name))
    }

    /// Resolves a tracked canonical device name by fallback `monitor_index` if monitor indices
    /// shifted slightly during a display topology refresh.
    pub fn device_name_for_monitor_index(&self, monitor_index: u32) -> Option<String> {
        self.pending
            .values()
            .find(|p| p.monitor_index == monitor_index)
            .map(|p| p.device_name.clone())
            .or_else(|| {
                self.baselines
                    .values()
                    .find(|b| b.monitor_index == monitor_index)
                    .map(|b| b.device_name.clone())
            })
    }

    /// Records a successfully applied display change, preserving the original pre-session baseline
    /// across chained resizes and preserving the last confirmed mode across chained unconfirmed
    /// resizes. Returns the unique rollback timer generation.
    pub fn record_apply(
        &mut self,
        device_name: &str,
        monitor_index: u32,
        prev_mode: DisplayModeEntry,
        prev_dpi_scale_pct: Option<u32>,
        auto_restore_on_disconnect: bool,
    ) -> u64 {
        let key = canonical_device_key(device_name);
        let created_baseline = if let Some(existing) = self.baselines.get_mut(&key) {
            existing.monitor_index = monitor_index;
            // Defer updating `existing.auto_restore_on_disconnect` until `confirm()` so a reverted
            // or timed-out second resize never clobbers the confirmed baseline's restore preference.
            false
        } else {
            self.baselines.insert(
                key.clone(),
                MonitorBaseline {
                    device_name: device_name.to_string(),
                    monitor_index,
                    mode: prev_mode,
                    dpi_scale_pct: prev_dpi_scale_pct,
                    auto_restore_on_disconnect,
                },
            );
            true
        };

        self.next_gen = self.next_gen.wrapping_add(1).max(1);
        let generation = self.next_gen;

        // If another unconfirmed change was already pending on this monitor, keep its
        // `revert_mode` and `created_baseline` so timeout always returns to the last *confirmed*
        // state rather than an unconfirmed intermediate resolution!
        let (revert_mode, revert_dpi, pend_created_baseline) =
            if let Some(prev_pend) = self.pending.remove(&key) {
                (
                    prev_pend.revert_mode,
                    prev_pend.revert_dpi_scale_pct,
                    prev_pend.created_baseline,
                )
            } else {
                (prev_mode, prev_dpi_scale_pct, created_baseline)
            };

        self.pending.insert(
            key,
            PendingConfirmation {
                device_name: device_name.to_string(),
                monitor_index,
                generation,
                revert_mode,
                revert_dpi_scale_pct: revert_dpi,
                created_baseline: pend_created_baseline,
                pending_auto_restore: auto_restore_on_disconnect,
            },
        );
        generation
    }

    /// Confirms the active pending resize for `device_name`, cancelling its 15-second rollback
    /// timer while retaining the pre-session baseline for future `RestoreOriginal` / disconnect.
    pub fn confirm(&mut self, device_name: &str) -> bool {
        let key = canonical_device_key(device_name);
        let Some(pend) = self.pending.remove(&key) else {
            return false;
        };
        if let Some(baseline) = self.baselines.get_mut(&key) {
            baseline.auto_restore_on_disconnect = pend.pending_auto_restore;
        }
        true
    }

    /// Drops a timed-out pending confirmation whose OS revert failed (e.g. UAC / Lock Screen)
    /// without committing `pending_auto_restore`, forcing `auto_restore_on_disconnect = true` on
    /// the retained baseline so disconnect auto-restore always recovers the monitor safely.
    pub fn abandon_expired_pending_force_auto_restore(
        &mut self,
        device_name: &str,
        expected_gen: u64,
    ) -> bool {
        let key = canonical_device_key(device_name);
        let matches = self
            .pending
            .get(&key)
            .is_some_and(|p| p.generation == expected_gen);
        if !matches {
            return false;
        }
        self.pending.remove(&key);
        if let Some(baseline) = self.baselines.get_mut(&key) {
            baseline.auto_restore_on_disconnect = true;
        }
        true
    }

    /// Re-inserts a baseline whose disconnect auto-restore failed transiently (e.g. Lock Screen),
    /// ensuring a subsequent disconnect or explicit `RestoreOriginal` can still recover it.
    pub fn restore_failed_disconnect_baseline(&mut self, target: DisconnectRestoreTarget) {
        let key = canonical_device_key(&target.device_name);
        self.baselines.entry(key).or_insert(MonitorBaseline {
            device_name: target.device_name,
            monitor_index: target.monitor_index,
            mode: target.mode,
            dpi_scale_pct: target.dpi_scale_pct,
            auto_restore_on_disconnect: true,
        });
    }

    /// Peeks at a pending confirmation if its generation matches `expected_gen` without mutating
    /// tracker state yet (so a transient OS restore failure under UAC/Lock Screen retains it).
    pub fn peek_expired_pending(
        &self,
        device_name: &str,
        expected_gen: u64,
    ) -> Option<PendingConfirmation> {
        let key = canonical_device_key(device_name);
        self.pending
            .get(&key)
            .filter(|p| p.generation == expected_gen)
            .cloned()
    }

    /// Consumes a pending confirmation if and only if its generation matches `expected_gen`.
    /// Also removes the baseline when the reverted change was the one that created it.
    pub fn take_expired_pending(
        &mut self,
        device_name: &str,
        expected_gen: u64,
    ) -> Option<PendingConfirmation> {
        let key = canonical_device_key(device_name);
        let matches = self
            .pending
            .get(&key)
            .is_some_and(|p| p.generation == expected_gen);
        if !matches {
            return None;
        }
        let expired = self.pending.remove(&key)?;
        if expired.created_baseline {
            self.baselines.remove(&key);
        }
        Some(expired)
    }

    /// Peeks at the currently pending unconfirmed resize without mutating tracker state.
    pub fn peek_pending_revert(&self, device_name: &str) -> Option<PendingConfirmation> {
        self.pending.get(&canonical_device_key(device_name)).cloned()
    }

    /// Consumes the currently pending unconfirmed resize for `device_name` (used by explicit
    /// `RevertPending` clicks in the 15-second Keep/Revert banner). Removes the baseline ONLY
    /// if the reverted change was the first resize that created it.
    pub fn take_pending_revert(&mut self, device_name: &str) -> Option<PendingConfirmation> {
        let key = canonical_device_key(device_name);
        let pend = self.pending.remove(&key)?;
        if pend.created_baseline {
            self.baselines.remove(&key);
        }
        Some(pend)
    }

    /// Peeks at the pre-session baseline for `RestoreOriginal` without removing it yet.
    pub fn peek_restore_original(&self, device_name: &str) -> Option<MonitorBaseline> {
        self.baselines.get(&canonical_device_key(device_name)).cloned()
    }

    /// Removes and returns the pre-session baseline for `RestoreOriginal`, also cancelling any
    /// pending confirmation timer on that monitor.
    pub fn take_restore_original(&mut self, device_name: &str) -> Option<MonitorBaseline> {
        let key = canonical_device_key(device_name);
        self.pending.remove(&key);
        self.baselines.remove(&key)
    }

    /// Collects all monitors that must be restored when the last client disconnects (`force_all =
    /// false`) or the host process shuts down (`force_all = true`).
    ///
    /// - When `force_all == true`: restores every modified monitor back to its pre-session baseline.
    /// - When `force_all == false`: restores every monitor with `auto_restore_on_disconnect == true`
    ///   back to its baseline, AND reverts any still-unconfirmed change even if
    ///   `auto_restore_on_disconnect` was `false` so a mid-resize disconnect never strands a host.
    pub fn take_disconnect_restores(&mut self, force_all: bool) -> Vec<DisconnectRestoreTarget> {
        let mut out = Vec::new();
        if force_all {
            self.pending.clear();
            for (_, b) in self.baselines.drain() {
                out.push(DisconnectRestoreTarget {
                    device_name: b.device_name,
                    monitor_index: b.monitor_index,
                    mode: b.mode,
                    dpi_scale_pct: b.dpi_scale_pct,
                });
            }
            return out;
        }

        let keys_to_restore: Vec<String> = self
            .baselines
            .iter()
            .filter(|(_, b)| b.auto_restore_on_disconnect)
            .map(|(k, _)| k.clone())
            .collect();
        for key in keys_to_restore {
            self.pending.remove(&key);
            if let Some(b) = self.baselines.remove(&key) {
                out.push(DisconnectRestoreTarget {
                    device_name: b.device_name,
                    monitor_index: b.monitor_index,
                    mode: b.mode,
                    dpi_scale_pct: b.dpi_scale_pct,
                });
            }
        }

        // Unconditionally revert any remaining unconfirmed pending change so dropping a session
        // during an unreadable resolution never strands the remote workstation.
        let pending_keys: Vec<String> = self.pending.keys().cloned().collect();
        for key in pending_keys {
            if let Some(p) = self.pending.remove(&key) {
                if p.created_baseline {
                    self.baselines.remove(&key);
                }
                out.push(DisconnectRestoreTarget {
                    device_name: p.device_name,
                    monitor_index: p.monitor_index,
                    mode: p.revert_mode,
                    dpi_scale_pct: p.revert_dpi_scale_pct,
                });
            }
        }
        out
    }
}

/// Detects physical monitor vs. Windows Virtual Display Driver (VDD) presence on the host.
pub fn detect_headless_display_status() -> HeadlessDisplayStatus {
    #[cfg(target_os = "windows")]
    {
        win_display::detect_headless_display_status()
    }
    #[cfg(not(target_os = "windows"))]
    {
        HeadlessDisplayStatus {
            has_physical_monitor: true,
            vdd_detected: false,
            vdd_name: None,
            virtual_monitor_active: false,
        }
    }
}

/// Coordinates safe, serialized dynamic display resolution & DPI changes for `SharedHostState`.
#[derive(Default)]
pub struct HostDisplayManager {
    op_lock: Mutex<()>,
    tracker: Mutex<DisplayResizeTracker>,
}

/// Process-wide tracker of active or recently completed host-initiated OS display mode / DPI
/// mutations so capture threads can distinguish intentional display resizes from lock-screen/UAC
/// pauses and avoid spurious warnings or paused placeholder frames.
static DISPLAY_MODE_CHANGE_IN_FLIGHT: AtomicU32 = AtomicU32::new(0);
static DISPLAY_MODE_LAST_CHANGE_AT: Mutex<Option<Instant>> = Mutex::new(None);
const DISPLAY_MODE_SETTLE_WINDOW: Duration = Duration::from_millis(450);

struct DisplayModeChangeGuard;

impl DisplayModeChangeGuard {
    fn enter() -> Self {
        DISPLAY_MODE_CHANGE_IN_FLIGHT.fetch_add(1, Ordering::SeqCst);
        Self
    }
}

impl Drop for DisplayModeChangeGuard {
    fn drop(&mut self) {
        if let Ok(mut slot) = DISPLAY_MODE_LAST_CHANGE_AT.lock() {
            *slot = Some(Instant::now());
        }
        DISPLAY_MODE_CHANGE_IN_FLIGHT.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Returns `true` while an OS display resolution/DPI mutation is currently executing or within
/// the brief post-change DXGI settle window (`450 ms`).
pub fn is_display_mode_change_recent() -> bool {
    if DISPLAY_MODE_CHANGE_IN_FLIGHT.load(Ordering::Acquire) > 0 {
        return true;
    }
    DISPLAY_MODE_LAST_CHANGE_AT
        .lock()
        .ok()
        .and_then(|g| *g)
        .is_some_and(|at| at.elapsed() < DISPLAY_MODE_SETTLE_WINDOW)
}

/// Result of an `apply_mode` call including rollback timer metadata when a new mode was applied.
pub struct ApplyModeOutcome {
    pub response: DisplayModeResponsePayload,
    pub changed_os_mode: bool,
    pub pending_rollback: Option<(String, u32, u64)>,
}

impl HostDisplayManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_mode_change_recent(&self) -> bool {
        is_display_mode_change_recent()
    }

    /// Builds a lightweight unsolicited (`request_id: 0`) policy update notice without invoking
    /// blocking Win32 display queries, so toggling `Dynamic display resize` on the Host Card
    /// updates connected clients live without clobbering active `modified` / `awaiting_confirm` state.
    pub fn build_policy_update_notice(&self, resize_allowed: bool) -> DisplayModeResponsePayload {
        let (modified, awaiting_confirm) = {
            let tr = self.tracker.lock().unwrap_or_else(|e| e.into_inner());
            (tr.has_any_modified(), tr.has_any_awaiting_confirm())
        };
        DisplayModeResponsePayload {
            request_id: 0,
            ok: true,
            monitor_index: 0,
            current_mode: None,
            current_dpi_scale_pct: None,
            supported_modes: Vec::new(),
            modified,
            awaiting_confirm,
            confirm_timeout_secs: if awaiting_confirm {
                DISPLAY_MODE_CONFIRM_TIMEOUT_SECS
            } else {
                0
            },
            resize_allowed: Some(resize_allowed),
            headless_status: None,
            message: None,
            error: None,
            code: None,
        }
    }

    fn resolve_monitor(
        monitors: &[EnumeratedMonitor],
        monitor_index: u32,
    ) -> Option<EnumeratedMonitor> {
        monitors
            .iter()
            .find(|m| m.info.index == monitor_index)
            .cloned()
    }

    pub fn query_modes(
        &self,
        request_id: u64,
        monitor_index: u32,
        resize_allowed: bool,
    ) -> DisplayModeResponsePayload {
        let _op = self.op_lock.lock().unwrap_or_else(|e| e.into_inner());
        let headless = detect_headless_display_status();
        let monitors = enumerate_monitors();
        let Some(mon) = Self::resolve_monitor(&monitors, monitor_index) else {
            return DisplayModeResponsePayload {
                request_id,
                ok: false,
                monitor_index,
                current_mode: None,
                current_dpi_scale_pct: None,
                supported_modes: Vec::new(),
                modified: false,
                awaiting_confirm: false,
                confirm_timeout_secs: 0,
                resize_allowed: Some(resize_allowed),
                headless_status: Some(headless),
                message: None,
                error: Some(format!("Monitor {} was not found on this host.", monitor_index + 1)),
                code: Some(DisplayModeErrorCode::MonitorNotFound),
            };
        };

        let current_mode = os_get_current_mode(&mon.device_name).ok().or(Some(DisplayModeEntry {
            width: mon.info.width,
            height: mon.info.height,
            refresh_hz: 60,
        }));
        let current_dpi = os_get_dpi_scale_pct(&mon.device_name);
        let supported_modes = os_enumerate_modes(&mon.device_name, current_mode);
        let (modified, awaiting_confirm) = {
            let tr = self.tracker.lock().unwrap_or_else(|e| e.into_inner());
            (
                tr.is_modified(&mon.device_name),
                tr.is_awaiting_confirm(&mon.device_name),
            )
        };

        DisplayModeResponsePayload {
            request_id,
            ok: true,
            monitor_index,
            current_mode,
            current_dpi_scale_pct: current_dpi,
            supported_modes,
            modified,
            awaiting_confirm,
            confirm_timeout_secs: if awaiting_confirm {
                DISPLAY_MODE_CONFIRM_TIMEOUT_SECS
            } else {
                0
            },
            resize_allowed: Some(resize_allowed),
            headless_status: Some(headless),
            message: None,
            error: None,
            code: None,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn apply_mode(
        &self,
        request_id: u64,
        monitor_index: u32,
        width: u32,
        height: u32,
        refresh_hz: Option<u32>,
        dpi_scale_pct: Option<u32>,
        auto_restore_on_disconnect: bool,
        allow_display_resize: &AtomicBool,
    ) -> ApplyModeOutcome {
        let _op = self.op_lock.lock().unwrap_or_else(|e| e.into_inner());
        let resize_allowed = allow_display_resize.load(Ordering::Acquire);
        if !resize_allowed {
            let (modified, awaiting_confirm) = {
                let tr = self.tracker.lock().unwrap_or_else(|e| e.into_inner());
                (tr.has_any_modified(), tr.has_any_awaiting_confirm())
            };
            return ApplyModeOutcome {
                response: DisplayModeResponsePayload {
                    request_id,
                    ok: false,
                    monitor_index,
                    current_mode: None,
                    current_dpi_scale_pct: None,
                    supported_modes: Vec::new(),
                    modified,
                    awaiting_confirm,
                    confirm_timeout_secs: if awaiting_confirm {
                        DISPLAY_MODE_CONFIRM_TIMEOUT_SECS
                    } else {
                        0
                    },
                    resize_allowed: Some(false),
                    headless_status: None,
                    message: None,
                    error: Some(
                        "Remote display resizing is disabled on this host. Enable \"Dynamic display resize\" in Host Card Settings."
                            .into(),
                    ),
                    code: Some(DisplayModeErrorCode::PolicyDisabled),
                },
                changed_os_mode: false,
                pending_rollback: None,
            };
        }
        if let Some(target_dpi) = dpi_scale_pct
            && !SUPPORTED_DPI_SCALE_PRESETS.contains(&target_dpi)
        {
            return ApplyModeOutcome {
                response: DisplayModeResponsePayload {
                    request_id,
                    ok: false,
                    monitor_index,
                    current_mode: None,
                    current_dpi_scale_pct: None,
                    supported_modes: Vec::new(),
                    modified: false,
                    awaiting_confirm: false,
                    confirm_timeout_secs: 0,
                    resize_allowed: Some(allow_display_resize.load(Ordering::Acquire)),
                    headless_status: None,
                    message: None,
                    error: Some(format!("Unsupported DPI scale preset {target_dpi}%.")),
                    code: Some(DisplayModeErrorCode::UnsupportedMode),
                },
                changed_os_mode: false,
                pending_rollback: None,
            };
        }
        let headless = detect_headless_display_status();
        let monitors = enumerate_monitors();
        let Some(mon) = Self::resolve_monitor(&monitors, monitor_index) else {
            return ApplyModeOutcome {
                response: DisplayModeResponsePayload {
                    request_id,
                    ok: false,
                    monitor_index,
                    current_mode: None,
                    current_dpi_scale_pct: None,
                    supported_modes: Vec::new(),
                    modified: false,
                    awaiting_confirm: false,
                    confirm_timeout_secs: 0,
                    resize_allowed: Some(allow_display_resize.load(Ordering::Acquire)),
                    headless_status: Some(headless),
                    message: None,
                    error: Some(format!("Monitor {} was not found on this host.", monitor_index + 1)),
                    code: Some(DisplayModeErrorCode::MonitorNotFound),
                },
                changed_os_mode: false,
                pending_rollback: None,
            };
        };

        let prev_mode = match os_get_current_mode(&mon.device_name) {
            Ok(m) => m,
            Err(err) => {
                return ApplyModeOutcome {
                    response: DisplayModeResponsePayload {
                        request_id,
                        ok: false,
                        monitor_index,
                        current_mode: None,
                        current_dpi_scale_pct: None,
                        supported_modes: Vec::new(),
                        modified: false,
                        awaiting_confirm: false,
                        confirm_timeout_secs: 0,
                        resize_allowed: Some(allow_display_resize.load(Ordering::Acquire)),
                        headless_status: Some(headless),
                        message: None,
                        error: Some(err),
                        code: Some(DisplayModeErrorCode::OsFailed),
                    },
                    changed_os_mode: false,
                    pending_rollback: None,
                };
            }
        };
        let prev_dpi = os_get_dpi_scale_pct(&mon.device_name);

        let res_differs = prev_mode.width != width
            || prev_mode.height != height
            || refresh_hz.is_some_and(|hz| hz != prev_mode.refresh_hz);
        let dpi_differs = dpi_scale_pct.is_some_and(|target| prev_dpi != Some(target));

        if !res_differs && !dpi_differs {
            let (modified, awaiting_confirm) = {
                let tr = self.tracker.lock().unwrap_or_else(|e| e.into_inner());
                (
                    tr.is_modified(&mon.device_name),
                    tr.is_awaiting_confirm(&mon.device_name),
                )
            };
            let modes = os_enumerate_modes(&mon.device_name, Some(prev_mode));
            return ApplyModeOutcome {
                response: DisplayModeResponsePayload {
                    request_id,
                    ok: true,
                    monitor_index,
                    current_mode: Some(prev_mode),
                    current_dpi_scale_pct: prev_dpi,
                    supported_modes: modes,
                    modified,
                    awaiting_confirm,
                    confirm_timeout_secs: if awaiting_confirm {
                        DISPLAY_MODE_CONFIRM_TIMEOUT_SECS
                    } else {
                        0
                    },
                    resize_allowed: Some(allow_display_resize.load(Ordering::Acquire)),
                    headless_status: Some(headless),
                    message: Some(format!(
                        "Display is already at {}×{} ({} Hz).",
                        prev_mode.width, prev_mode.height, prev_mode.refresh_hz
                    )),
                    error: None,
                    code: None,
                },
                changed_os_mode: false,
                pending_rollback: None,
            };
        }

        let mut applied_mode = prev_mode;
        if res_differs {
            match os_apply_resolution_safe(&mon.device_name, width, height, refresh_hz) {
                Ok(m) => {
                    applied_mode = m;
                }
                Err((code, err)) => {
                    let (modified, awaiting_confirm) = {
                        let tr = self.tracker.lock().unwrap_or_else(|e| e.into_inner());
                        (
                            tr.is_modified(&mon.device_name),
                            tr.is_awaiting_confirm(&mon.device_name),
                        )
                    };
                    let modes = os_enumerate_modes(&mon.device_name, Some(prev_mode));
                    return ApplyModeOutcome {
                        response: DisplayModeResponsePayload {
                            request_id,
                            ok: false,
                            monitor_index,
                            current_mode: Some(prev_mode),
                            current_dpi_scale_pct: prev_dpi,
                            supported_modes: modes,
                            modified,
                            awaiting_confirm,
                            confirm_timeout_secs: if awaiting_confirm {
                                DISPLAY_MODE_CONFIRM_TIMEOUT_SECS
                            } else {
                                0
                            },
                            resize_allowed: Some(allow_display_resize.load(Ordering::Acquire)),
                            headless_status: Some(headless),
                            message: None,
                            error: Some(err),
                            code: Some(code),
                        },
                        changed_os_mode: false,
                        pending_rollback: None,
                    };
                }
            }
        }

        let mut dpi_note: Option<String> = None;
        let applied_dpi = if let Some(target_dpi) = dpi_scale_pct {
            match os_set_dpi_scale_pct(&mon.device_name, target_dpi) {
                Ok(actual) => Some(actual),
                Err(err) => {
                    if !res_differs {
                        // DPI-only request failed cleanly: report error without modifying baseline.
                        let (modified, awaiting_confirm) = {
                            let tr = self.tracker.lock().unwrap_or_else(|e| e.into_inner());
                            (
                                tr.is_modified(&mon.device_name),
                                tr.is_awaiting_confirm(&mon.device_name),
                            )
                        };
                        let modes = os_enumerate_modes(&mon.device_name, Some(prev_mode));
                        return ApplyModeOutcome {
                            response: DisplayModeResponsePayload {
                                request_id,
                                ok: false,
                                monitor_index,
                                current_mode: Some(prev_mode),
                                current_dpi_scale_pct: prev_dpi,
                                supported_modes: modes,
                                modified,
                                awaiting_confirm,
                                confirm_timeout_secs: if awaiting_confirm {
                                    DISPLAY_MODE_CONFIRM_TIMEOUT_SECS
                                } else {
                                    0
                                },
                                resize_allowed: Some(allow_display_resize.load(Ordering::Acquire)),
                                headless_status: Some(headless),
                                message: None,
                                error: Some(err),
                                code: Some(DisplayModeErrorCode::UnsupportedMode),
                            },
                            changed_os_mode: false,
                            pending_rollback: None,
                        };
                    }
                    tracing::warn!(
                        "Resolution changed on {}, but DPI scale {target_dpi}% was skipped: {err}",
                        mon.device_name
                    );
                    dpi_note = Some(format!("DPI {target_dpi}% not supported by display driver"));
                    os_get_dpi_scale_pct(&mon.device_name)
                }
            }
        } else {
            os_get_dpi_scale_pct(&mon.device_name)
        };

        let generation = {
            let mut tr = self.tracker.lock().unwrap_or_else(|e| e.into_inner());
            tr.record_apply(
                &mon.device_name,
                monitor_index,
                prev_mode,
                prev_dpi,
                auto_restore_on_disconnect,
            )
        };
        let modes = os_enumerate_modes(&mon.device_name, Some(applied_mode));
        let mut msg = format!(
            "Applied {}×{} ({} Hz)",
            applied_mode.width, applied_mode.height, applied_mode.refresh_hz
        );
        if let Some(dpi) = applied_dpi {
            msg.push_str(&format!(" · {dpi}% DPI"));
        }
        if let Some(note) = dpi_note {
            msg.push_str(&format!(" ({note})"));
        }
        msg.push_str(&format!(
            " — confirm within {DISPLAY_MODE_CONFIRM_TIMEOUT_SECS}s."
        ));

        tracing::info!(
            "Applied dynamic display mode on {} (monitor {}): {}×{}@{}Hz (dpi={:?}, gen={})",
            mon.device_name,
            monitor_index,
            applied_mode.width,
            applied_mode.height,
            applied_mode.refresh_hz,
            applied_dpi,
            generation
        );

        ApplyModeOutcome {
            response: DisplayModeResponsePayload {
                request_id,
                ok: true,
                monitor_index,
                current_mode: Some(applied_mode),
                current_dpi_scale_pct: applied_dpi,
                supported_modes: modes,
                modified: true,
                awaiting_confirm: true,
                confirm_timeout_secs: DISPLAY_MODE_CONFIRM_TIMEOUT_SECS,
                resize_allowed: Some(allow_display_resize.load(Ordering::Acquire)),
                headless_status: Some(headless),
                message: Some(msg),
                error: None,
                code: None,
            },
            changed_os_mode: true,
            pending_rollback: Some((mon.device_name, monitor_index, generation)),
        }
    }

    pub fn confirm_mode(
        &self,
        request_id: u64,
        monitor_index: u32,
        resize_allowed: bool,
    ) -> DisplayModeResponsePayload {
        let _op = self.op_lock.lock().unwrap_or_else(|e| e.into_inner());
        let headless = detect_headless_display_status();
        let monitors = enumerate_monitors();
        let device_name = Self::resolve_monitor(&monitors, monitor_index)
            .map(|m| m.device_name)
            .or_else(|| {
                self.tracker
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .device_name_for_monitor_index(monitor_index)
            });

        let Some(device_name) = device_name else {
            return DisplayModeResponsePayload {
                request_id,
                ok: false,
                monitor_index,
                current_mode: None,
                current_dpi_scale_pct: None,
                supported_modes: Vec::new(),
                modified: false,
                awaiting_confirm: false,
                confirm_timeout_secs: 0,
                resize_allowed: Some(resize_allowed),
                headless_status: Some(headless),
                message: None,
                error: Some(format!("Monitor {} was not found on this host.", monitor_index + 1)),
                code: Some(DisplayModeErrorCode::MonitorNotFound),
            };
        };

        let (confirmed, modified) = {
            let mut tr = self.tracker.lock().unwrap_or_else(|e| e.into_inner());
            let confirmed = tr.confirm(&device_name);
            (confirmed, tr.is_modified(&device_name))
        };
        let current_mode = os_get_current_mode(&device_name).ok();
        let current_dpi = os_get_dpi_scale_pct(&device_name);
        let supported_modes = os_enumerate_modes(&device_name, current_mode);

        DisplayModeResponsePayload {
            request_id,
            ok: true,
            monitor_index,
            current_mode,
            current_dpi_scale_pct: current_dpi,
            supported_modes,
            modified,
            awaiting_confirm: false,
            confirm_timeout_secs: 0,
            resize_allowed: Some(resize_allowed),
            headless_status: Some(headless),
            message: Some(if confirmed {
                "Display settings kept (will auto-restore on disconnect).".into()
            } else {
                "Display settings are already confirmed.".into()
            }),
            error: None,
            code: None,
        }
    }

    /// Reverts ONLY the active unconfirmed change on `monitor_index` back to the last confirmed
    /// mode (matching the 15-second rollback timer). Preserves the pre-session baseline if an
    /// earlier change on this monitor was already confirmed.
    pub fn revert_pending(
        &self,
        request_id: u64,
        monitor_index: u32,
        resize_allowed: bool,
    ) -> (DisplayModeResponsePayload, bool) {
        let _op = self.op_lock.lock().unwrap_or_else(|e| e.into_inner());
        let headless = detect_headless_display_status();
        let monitors = enumerate_monitors();
        let device_name = Self::resolve_monitor(&monitors, monitor_index)
            .map(|m| m.device_name)
            .or_else(|| {
                self.tracker
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .device_name_for_monitor_index(monitor_index)
            });

        let Some(device_name) = device_name else {
            return (
                DisplayModeResponsePayload {
                    request_id,
                    ok: false,
                    monitor_index,
                    current_mode: None,
                    current_dpi_scale_pct: None,
                    supported_modes: Vec::new(),
                    modified: false,
                    awaiting_confirm: false,
                    confirm_timeout_secs: 0,
                    resize_allowed: Some(resize_allowed),
                    headless_status: Some(headless),
                    message: None,
                    error: Some(format!("Monitor {} was not found on this host.", monitor_index + 1)),
                    code: Some(DisplayModeErrorCode::MonitorNotFound),
                },
                false,
            );
        };

        let pend = {
            let tr = self.tracker.lock().unwrap_or_else(|e| e.into_inner());
            let Some(p) = tr.peek_pending_revert(&device_name) else {
                let is_mod = tr.is_modified(&device_name);
                drop(tr);
                let current_mode = os_get_current_mode(&device_name).ok();
                let current_dpi = os_get_dpi_scale_pct(&device_name);
                let supported_modes = os_enumerate_modes(&device_name, current_mode);
                return (
                    DisplayModeResponsePayload {
                        request_id,
                        ok: true,
                        monitor_index,
                        current_mode,
                        current_dpi_scale_pct: current_dpi,
                        supported_modes,
                        modified: is_mod,
                        awaiting_confirm: false,
                        confirm_timeout_secs: 0,
                        resize_allowed: Some(resize_allowed),
                        headless_status: Some(headless),
                        message: Some("No unconfirmed display change is pending.".into()),
                        error: None,
                        code: None,
                    },
                    false,
                );
            };
            p
        };

        let res_err = os_apply_resolution_safe(
            &pend.device_name,
            pend.revert_mode.width,
            pend.revert_mode.height,
            Some(pend.revert_mode.refresh_hz),
        )
        .or_else(|_| {
            os_apply_resolution_safe(
                &pend.device_name,
                pend.revert_mode.width,
                pend.revert_mode.height,
                None,
            )
        })
        .err();

        if let Some((_, err)) = res_err {
            // Keep pending & baseline intact on OS failure (e.g., transient UAC / Lock Screen)
            // so a retry or disconnect auto-restore can still recover the monitor cleanly.
            let (is_mod, is_awaiting) = {
                let tr = self.tracker.lock().unwrap_or_else(|e| e.into_inner());
                (
                    tr.is_modified(&pend.device_name),
                    tr.is_awaiting_confirm(&pend.device_name),
                )
            };
            let current_mode = os_get_current_mode(&pend.device_name).ok();
            let current_dpi = os_get_dpi_scale_pct(&pend.device_name);
            let supported_modes = os_enumerate_modes(&pend.device_name, current_mode);
            return (
                DisplayModeResponsePayload {
                    request_id,
                    ok: false,
                    monitor_index,
                    current_mode,
                    current_dpi_scale_pct: current_dpi,
                    supported_modes,
                    modified: is_mod,
                    awaiting_confirm: is_awaiting,
                    confirm_timeout_secs: if is_awaiting {
                        DISPLAY_MODE_CONFIRM_TIMEOUT_SECS
                    } else {
                        0
                    },
                    resize_allowed: Some(resize_allowed),
                    headless_status: Some(headless),
                    message: None,
                    error: Some(format!("Failed reverting display mode: {err}")),
                    code: Some(DisplayModeErrorCode::OsFailed),
                },
                false,
            );
        }

        if let Some(dpi) = pend.revert_dpi_scale_pct
            && let Err(err) = os_set_dpi_scale_pct(&pend.device_name, dpi)
        {
            tracing::warn!(
                "Failed reverting DPI {dpi}% on {}: {err}",
                pend.device_name
            );
        }

        let still_modified = {
            let mut tr = self.tracker.lock().unwrap_or_else(|e| e.into_inner());
            let _ = tr.take_pending_revert(&pend.device_name);
            tr.is_modified(&pend.device_name)
        };

        let current_mode = os_get_current_mode(&pend.device_name)
            .ok()
            .or(Some(pend.revert_mode));
        let current_dpi =
            os_get_dpi_scale_pct(&pend.device_name).or(pend.revert_dpi_scale_pct);
        let supported_modes = os_enumerate_modes(&pend.device_name, current_mode);

        tracing::info!(
            "Reverted unconfirmed display change on {} to {}×{}@{}Hz (still_modified={still_modified})",
            pend.device_name,
            pend.revert_mode.width,
            pend.revert_mode.height,
            pend.revert_mode.refresh_hz
        );

        (
            DisplayModeResponsePayload {
                request_id,
                ok: true,
                monitor_index,
                current_mode,
                current_dpi_scale_pct: current_dpi,
                supported_modes,
                modified: still_modified,
                awaiting_confirm: false,
                confirm_timeout_secs: 0,
                resize_allowed: Some(resize_allowed),
                headless_status: Some(headless),
                message: Some(format!(
                    "Reverted to {}×{}.",
                    pend.revert_mode.width, pend.revert_mode.height
                )),
                error: None,
                code: None,
            },
            true,
        )
    }

    pub fn restore_original(
        &self,
        request_id: u64,
        monitor_index: u32,
        resize_allowed: bool,
    ) -> (DisplayModeResponsePayload, bool) {
        let _op = self.op_lock.lock().unwrap_or_else(|e| e.into_inner());
        let headless = detect_headless_display_status();
        let monitors = enumerate_monitors();
        let device_name = Self::resolve_monitor(&monitors, monitor_index)
            .map(|m| m.device_name)
            .or_else(|| {
                self.tracker
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .device_name_for_monitor_index(monitor_index)
            });

        let Some(device_name) = device_name else {
            return (
                DisplayModeResponsePayload {
                    request_id,
                    ok: false,
                    monitor_index,
                    current_mode: None,
                    current_dpi_scale_pct: None,
                    supported_modes: Vec::new(),
                    modified: false,
                    awaiting_confirm: false,
                    confirm_timeout_secs: 0,
                    resize_allowed: Some(resize_allowed),
                    headless_status: Some(headless),
                    message: None,
                    error: Some(format!("Monitor {} was not found on this host.", monitor_index + 1)),
                    code: Some(DisplayModeErrorCode::MonitorNotFound),
                },
                false,
            );
        };

        let baseline = {
            let tr = self.tracker.lock().unwrap_or_else(|e| e.into_inner());
            tr.peek_restore_original(&device_name)
        };
        let Some(baseline) = baseline else {
            let current_mode = os_get_current_mode(&device_name).ok();
            let current_dpi = os_get_dpi_scale_pct(&device_name);
            let supported_modes = os_enumerate_modes(&device_name, current_mode);
            return (
                DisplayModeResponsePayload {
                    request_id,
                    ok: false,
                    monitor_index,
                    current_mode,
                    current_dpi_scale_pct: current_dpi,
                    supported_modes,
                    modified: false,
                    awaiting_confirm: false,
                    confirm_timeout_secs: 0,
                    resize_allowed: Some(resize_allowed),
                    headless_status: Some(headless),
                    message: None,
                    error: Some("No original display mode is recorded for this monitor.".into()),
                    code: Some(DisplayModeErrorCode::NoOriginalMode),
                },
                false,
            );
        };

        let res_err = os_apply_resolution_safe(
            &baseline.device_name,
            baseline.mode.width,
            baseline.mode.height,
            Some(baseline.mode.refresh_hz),
        )
        .or_else(|_| {
            os_apply_resolution_safe(
                &baseline.device_name,
                baseline.mode.width,
                baseline.mode.height,
                None,
            )
        })
        .err();

        if let Some((_, err)) = res_err {
            // Preserve the baseline in `tracker` so the operator can retry or disconnect auto-restore
            // recovers the original mode once UAC/Lock Screen clears.
            let is_awaiting = {
                let tr = self.tracker.lock().unwrap_or_else(|e| e.into_inner());
                tr.is_awaiting_confirm(&baseline.device_name)
            };
            let current_mode = os_get_current_mode(&baseline.device_name).ok();
            let current_dpi = os_get_dpi_scale_pct(&baseline.device_name);
            let supported_modes = os_enumerate_modes(&baseline.device_name, current_mode);
            tracing::warn!(
                "Failed restoring original resolution on {}: {err}",
                baseline.device_name
            );
            return (
                DisplayModeResponsePayload {
                    request_id,
                    ok: false,
                    monitor_index,
                    current_mode,
                    current_dpi_scale_pct: current_dpi,
                    supported_modes,
                    modified: true,
                    awaiting_confirm: is_awaiting,
                    confirm_timeout_secs: if is_awaiting {
                        DISPLAY_MODE_CONFIRM_TIMEOUT_SECS
                    } else {
                        0
                    },
                    resize_allowed: Some(resize_allowed),
                    headless_status: Some(headless),
                    message: None,
                    error: Some(format!("Failed restoring original resolution: {err}")),
                    code: Some(DisplayModeErrorCode::OsFailed),
                },
                false,
            );
        }

        if let Some(orig_dpi) = baseline.dpi_scale_pct
            && let Err(err) = os_set_dpi_scale_pct(&baseline.device_name, orig_dpi)
        {
            tracing::warn!(
                "Failed restoring original DPI {orig_dpi}% on {}: {err}",
                baseline.device_name
            );
        }

        {
            let mut tr = self.tracker.lock().unwrap_or_else(|e| e.into_inner());
            let _ = tr.take_restore_original(&baseline.device_name);
        }

        let current_mode = os_get_current_mode(&baseline.device_name)
            .ok()
            .or(Some(baseline.mode));
        let current_dpi = os_get_dpi_scale_pct(&baseline.device_name).or(baseline.dpi_scale_pct);
        let supported_modes = os_enumerate_modes(&baseline.device_name, current_mode);

        tracing::info!(
            "Restored original display mode on {}: {}×{}@{}Hz (dpi={:?})",
            baseline.device_name,
            baseline.mode.width,
            baseline.mode.height,
            baseline.mode.refresh_hz,
            baseline.dpi_scale_pct
        );

        (
            DisplayModeResponsePayload {
                request_id,
                ok: true,
                monitor_index,
                current_mode,
                current_dpi_scale_pct: current_dpi,
                supported_modes,
                modified: false,
                awaiting_confirm: false,
                confirm_timeout_secs: 0,
                resize_allowed: Some(resize_allowed),
                headless_status: Some(headless),
                message: Some(format!(
                    "Restored original display mode ({}×{}).",
                    baseline.mode.width, baseline.mode.height
                )),
                error: None,
                code: None,
            },
            true,
        )
    }

    /// Invoked after the 15-second confirmation timer expires. Reverts to the previous confirmed
    /// mode if and only if `expected_gen` is still unconfirmed. Returns an unsolicited
    /// (`request_id: 0`) `DisplayModeResponsePayload` to broadcast to connected clients.
    pub fn handle_confirm_timeout(
        &self,
        device_name: &str,
        monitor_index: u32,
        expected_gen: u64,
        resize_allowed: bool,
    ) -> Option<DisplayModeResponsePayload> {
        let _op = self.op_lock.lock().unwrap_or_else(|e| e.into_inner());
        let expired = {
            let tr = self.tracker.lock().unwrap_or_else(|e| e.into_inner());
            tr.peek_expired_pending(device_name, expected_gen)?
        };

        tracing::info!(
            "Display mode confirmation timed out on {} (gen={}) — reverting to {}×{}@{}Hz",
            expired.device_name,
            expected_gen,
            expired.revert_mode.width,
            expired.revert_mode.height,
            expired.revert_mode.refresh_hz
        );

        let res_err = os_apply_resolution_safe(
            &expired.device_name,
            expired.revert_mode.width,
            expired.revert_mode.height,
            Some(expired.revert_mode.refresh_hz),
        )
        .or_else(|_| {
            os_apply_resolution_safe(
                &expired.device_name,
                expired.revert_mode.width,
                expired.revert_mode.height,
                None,
            )
        })
        .err();

        if let Some((_, err)) = res_err {
            tracing::warn!(
                "Display mode timeout revert failed on {} (retaining baseline for recovery): {err}",
                expired.device_name
            );
            // Clear the expired pending confirmation WITHOUT committing `pending_auto_restore` and
            // force `auto_restore_on_disconnect = true` on the retained baseline so disconnect
            // recovery or `RestoreOriginal` is guaranteed to restore the monitor once UAC clears.
            let still_modified = {
                let mut tr = self.tracker.lock().unwrap_or_else(|e| e.into_inner());
                let _ = tr.abandon_expired_pending_force_auto_restore(
                    &expired.device_name,
                    expected_gen,
                );
                tr.is_modified(&expired.device_name)
            };
            let current_mode = os_get_current_mode(&expired.device_name).ok();
            let current_dpi = os_get_dpi_scale_pct(&expired.device_name);
            let supported_modes = os_enumerate_modes(&expired.device_name, current_mode);
            let headless = detect_headless_display_status();
            return Some(DisplayModeResponsePayload {
                request_id: 0,
                ok: false,
                monitor_index,
                current_mode,
                current_dpi_scale_pct: current_dpi,
                supported_modes,
                modified: still_modified,
                awaiting_confirm: false,
                confirm_timeout_secs: 0,
                resize_allowed: Some(resize_allowed),
                headless_status: Some(headless),
                message: None,
                error: Some(format!(
                    "Display mode timed out, but Windows rejected auto-revert: {err}"
                )),
                code: Some(DisplayModeErrorCode::OsFailed),
            });
        }

        if let Some(dpi) = expired.revert_dpi_scale_pct
            && let Err(err) = os_set_dpi_scale_pct(&expired.device_name, dpi)
        {
            tracing::warn!(
                "Failed reverting DPI {dpi}% on timeout for {}: {err}",
                expired.device_name
            );
        }

        let still_modified = {
            let mut tr = self.tracker.lock().unwrap_or_else(|e| e.into_inner());
            let _ = tr.take_expired_pending(device_name, expected_gen);
            tr.is_modified(device_name)
        };

        let current_mode = os_get_current_mode(&expired.device_name)
            .ok()
            .or(Some(expired.revert_mode));
        let current_dpi =
            os_get_dpi_scale_pct(&expired.device_name).or(expired.revert_dpi_scale_pct);
        let supported_modes = os_enumerate_modes(&expired.device_name, current_mode);
        let headless = detect_headless_display_status();

        Some(DisplayModeResponsePayload {
            request_id: 0,
            ok: true,
            monitor_index,
            current_mode,
            current_dpi_scale_pct: current_dpi,
            supported_modes,
            modified: still_modified,
            awaiting_confirm: false,
            confirm_timeout_secs: 0,
            resize_allowed: Some(resize_allowed),
            headless_status: Some(headless),
            message: Some(format!(
                "Display mode not confirmed — reverted to {}×{}.",
                expired.revert_mode.width, expired.revert_mode.height
            )),
            error: None,
            code: None,
        })
    }

    /// Restores auto-restore baselines when the last client disconnects (`force_all = false`) or
    /// all modified monitors on host shutdown (`force_all = true`). Returns how many monitors were
    /// restored.
    pub fn restore_on_disconnect_or_shutdown(&self, force_all: bool) -> usize {
        let _op = self.op_lock.lock().unwrap_or_else(|e| e.into_inner());
        let targets = {
            let mut tr = self.tracker.lock().unwrap_or_else(|e| e.into_inner());
            tr.take_disconnect_restores(force_all)
        };
        let mut restored_count = 0usize;
        let mut failed_targets: Vec<DisconnectRestoreTarget> = Vec::new();
        for target in targets {
            tracing::info!(
                "Auto-restoring display {} to {}×{}@{}Hz (dpi={:?}, shutdown={force_all})",
                target.device_name,
                target.mode.width,
                target.mode.height,
                target.mode.refresh_hz,
                target.dpi_scale_pct
            );
            let res = os_apply_resolution_safe(
                &target.device_name,
                target.mode.width,
                target.mode.height,
                Some(target.mode.refresh_hz),
            )
            .or_else(|_| {
                os_apply_resolution_safe(
                    &target.device_name,
                    target.mode.width,
                    target.mode.height,
                    None,
                )
            });
            match res {
                Ok(_) => {
                    restored_count += 1;
                    if let Some(dpi) = target.dpi_scale_pct {
                        let _ = os_set_dpi_scale_pct(&target.device_name, dpi);
                    }
                }
                Err((_, err)) => {
                    tracing::warn!(
                        "Failed auto-restoring display {} on {}: {err}",
                        target.device_name,
                        if force_all { "shutdown" } else { "disconnect" }
                    );
                    if !force_all {
                        failed_targets.push(target);
                    }
                }
            }
        }
        if !failed_targets.is_empty() {
            let mut tr = self.tracker.lock().unwrap_or_else(|e| e.into_inner());
            for target in failed_targets {
                tr.restore_failed_disconnect_baseline(target);
            }
        }
        restored_count
    }
}

fn os_get_current_mode(device_name: &str) -> Result<DisplayModeEntry, String> {
    #[cfg(target_os = "windows")]
    {
        win_display::get_current_mode(device_name)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = device_name;
        Ok(DisplayModeEntry {
            width: 1280,
            height: 720,
            refresh_hz: 60,
        })
    }
}

fn os_enumerate_modes(
    device_name: &str,
    current: Option<DisplayModeEntry>,
) -> Vec<DisplayModeEntry> {
    #[cfg(target_os = "windows")]
    {
        win_display::enumerate_modes(device_name, current)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = device_name;
        normalize_display_modes(&[], current)
    }
}

fn os_apply_resolution_safe(
    device_name: &str,
    width: u32,
    height: u32,
    refresh_hz: Option<u32>,
) -> Result<DisplayModeEntry, (DisplayModeErrorCode, String)> {
    let _mode_guard = DisplayModeChangeGuard::enter();
    #[cfg(target_os = "windows")]
    {
        win_display::apply_resolution_safe(device_name, width, height, refresh_hz)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (device_name, width, height, refresh_hz);
        Err((
            DisplayModeErrorCode::OsFailed,
            "Dynamic display resizing is only supported on Windows hosts.".into(),
        ))
    }
}

fn os_get_dpi_scale_pct(device_name: &str) -> Option<u32> {
    #[cfg(target_os = "windows")]
    {
        win_display::get_dpi_scale_pct(device_name)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = device_name;
        None
    }
}

fn os_set_dpi_scale_pct(device_name: &str, target_pct: u32) -> Result<u32, String> {
    // Allow restoring any valid Windows DisplayConfig DPI percentage (100%..=500%) so 4K HiDPI
    // hosts (225%, 250%, 300%) always revert/restore cleanly; inbound ApplyMode requests are
    // separately constrained to `SUPPORTED_DPI_SCALE_PRESETS`.
    if !DPI_SCALE_VALUES.contains(&target_pct) {
        return Err(format!("Unsupported DPI scale {target_pct}%."));
    }
    let _mode_guard = DisplayModeChangeGuard::enter();
    #[cfg(target_os = "windows")]
    {
        win_display::set_dpi_scale_pct(device_name, target_pct)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = device_name;
        Err("Dynamic DPI scaling is only supported on Windows hosts.".into())
    }
}

#[cfg(target_os = "windows")]
mod win_display {
    use super::{
        DPI_SCALE_VALUES, classify_vdd_adapter_name, is_non_physical_fallback_adapter,
        normalize_display_modes,
    };
    use versyxdesk_core::desktop::native_proto::{
        DisplayModeEntry, DisplayModeErrorCode, HeadlessDisplayStatus,
    };
    use windows::Win32::Devices::Display::{
        DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_HEADER,
        DISPLAYCONFIG_DEVICE_INFO_TYPE, DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO,
        DISPLAYCONFIG_SOURCE_DEVICE_NAME, DisplayConfigGetDeviceInfo, DisplayConfigSetDeviceInfo,
        GetDisplayConfigBufferSizes, QDC_ONLY_ACTIVE_PATHS, QueryDisplayConfig,
    };
    use windows::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, LUID};
    use windows::Win32::Graphics::Gdi::{
        CDS_TEST, CDS_TYPE, ChangeDisplaySettingsExW, DEVMODEW, DISP_CHANGE_SUCCESSFUL,
        DISPLAY_DEVICE_ACTIVE, DISPLAY_DEVICE_ATTACHED_TO_DESKTOP, DISPLAY_DEVICE_MIRRORING_DRIVER,
        DISPLAY_DEVICE_STATE_FLAGS, DISPLAY_DEVICEW, DM_DISPLAYFREQUENCY, DM_PELSHEIGHT,
        DM_PELSWIDTH, ENUM_CURRENT_SETTINGS, ENUM_DISPLAY_SETTINGS_MODE, EnumDisplayDevicesW,
        EnumDisplaySettingsExW,
    };
    use windows::core::PCWSTR;

    const DISPLAYCONFIG_DEVICE_INFO_GET_DPI_SCALE: i32 = -3;
    const DISPLAYCONFIG_DEVICE_INFO_SET_DPI_SCALE: i32 = -4;

    /// Normalizes Windows' `0`/`1` "hardware default refresh rate" sentinel (common on VDDs) to 60 Hz.
    #[inline]
    fn normalize_devmode_hz(raw_hz: u32) -> u32 {
        if raw_hz <= 1 { 60 } else { raw_hz }
    }

    #[repr(C)]
    struct DisplayConfigSourceDpiScaleGet {
        header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
        min_scale_rel: i32,
        cur_scale_rel: i32,
        max_scale_rel: i32,
    }

    #[repr(C)]
    struct DisplayConfigSourceDpiScaleSet {
        header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
        scale_rel: i32,
    }

    fn to_wide_null(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn wide_buf_to_string(buf: &[u16]) -> String {
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        String::from_utf16_lossy(&buf[..len])
    }

    pub fn detect_headless_display_status() -> HeadlessDisplayStatus {
        let mut has_physical_monitor = false;
        let mut vdd_detected = false;
        let mut vdd_name: Option<String> = None;
        let mut virtual_monitor_active = false;

        for idx in 0u32..64 {
            let mut adapter = DISPLAY_DEVICEW {
                cb: std::mem::size_of::<DISPLAY_DEVICEW>() as u32,
                ..Default::default()
            };
            let ok = unsafe { EnumDisplayDevicesW(PCWSTR::null(), idx, &mut adapter, 0) }.as_bool();
            if !ok {
                break;
            }
            if (adapter.StateFlags & DISPLAY_DEVICE_MIRRORING_DRIVER)
                != DISPLAY_DEVICE_STATE_FLAGS(0)
            {
                continue;
            }
            let attached = (adapter.StateFlags & DISPLAY_DEVICE_ATTACHED_TO_DESKTOP)
                != DISPLAY_DEVICE_STATE_FLAGS(0);
            let adapter_str = wide_buf_to_string(&adapter.DeviceString);
            let adapter_id = wide_buf_to_string(&adapter.DeviceID);

            let adapter_vdd = classify_vdd_adapter_name(&adapter_str, &adapter_id);
            let mut active_child_vdd: Option<&'static str> = None;
            let mut inactive_child_vdd: Option<&'static str> = None;
            if adapter_vdd.is_none() {
                // Also inspect child monitor devices under this adapter so Indirect Display Drivers
                // exposing a virtual monitor child are recognized cleanly, requiring
                // `DISPLAY_DEVICE_ACTIVE` before treating a virtual monitor as active or
                // suppressing physical monitor presence on the same adapter.
                for mon_idx in 0u32..8 {
                    let mut mon = DISPLAY_DEVICEW {
                        cb: std::mem::size_of::<DISPLAY_DEVICEW>() as u32,
                        ..Default::default()
                    };
                    let mon_ok = unsafe {
                        EnumDisplayDevicesW(PCWSTR(adapter.DeviceName.as_ptr()), mon_idx, &mut mon, 0)
                    }
                    .as_bool();
                    if !mon_ok {
                        break;
                    }
                    let mon_str = wide_buf_to_string(&mon.DeviceString);
                    let mon_id = wide_buf_to_string(&mon.DeviceID);
                    if let Some(label) = classify_vdd_adapter_name(&mon_str, &mon_id) {
                        let mon_active = (mon.StateFlags & DISPLAY_DEVICE_ACTIVE)
                            != DISPLAY_DEVICE_STATE_FLAGS(0);
                        if mon_active {
                            active_child_vdd = Some(label);
                            break;
                        } else if inactive_child_vdd.is_none() {
                            inactive_child_vdd = Some(label);
                        }
                    }
                }
            }

            if let Some(label) = adapter_vdd.or(active_child_vdd) {
                vdd_detected = true;
                if attached {
                    virtual_monitor_active = true;
                    vdd_name = Some(label.to_string());
                } else if vdd_name.is_none() {
                    vdd_name = Some(label.to_string());
                }
            } else {
                if let Some(label) = inactive_child_vdd {
                    vdd_detected = true;
                    if vdd_name.is_none() {
                        vdd_name = Some(label.to_string());
                    }
                }
                if attached && !is_non_physical_fallback_adapter(&adapter_str) {
                    has_physical_monitor = true;
                }
            }
        }

        HeadlessDisplayStatus {
            has_physical_monitor,
            vdd_detected,
            vdd_name,
            virtual_monitor_active,
        }
        .sanitized()
    }

    pub fn get_current_mode(device_name: &str) -> Result<DisplayModeEntry, String> {
        let wide = to_wide_null(device_name);
        let mut dm = DEVMODEW {
            dmSize: std::mem::size_of::<DEVMODEW>() as u16,
            ..Default::default()
        };
        let ok = unsafe {
            EnumDisplaySettingsExW(
                PCWSTR(wide.as_ptr()),
                ENUM_CURRENT_SETTINGS,
                &mut dm,
                Default::default(),
            )
        }
        .as_bool();
        if !ok {
            return Err(format!(
                "Failed querying current display mode for {device_name}."
            ));
        }
        Ok(DisplayModeEntry {
            width: dm.dmPelsWidth,
            height: dm.dmPelsHeight,
            refresh_hz: normalize_devmode_hz(dm.dmDisplayFrequency).clamp(24, 360),
        })
    }

    pub fn enumerate_modes(
        device_name: &str,
        current: Option<DisplayModeEntry>,
    ) -> Vec<DisplayModeEntry> {
        let wide = to_wide_null(device_name);
        let mut raw = Vec::new();
        for mode_num in 0u32..2048 {
            let mut dm = DEVMODEW {
                dmSize: std::mem::size_of::<DEVMODEW>() as u16,
                ..Default::default()
            };
            let ok = unsafe {
                EnumDisplaySettingsExW(
                    PCWSTR(wide.as_ptr()),
                    ENUM_DISPLAY_SETTINGS_MODE(mode_num),
                    &mut dm,
                    Default::default(),
                )
            }
            .as_bool();
            if !ok {
                break;
            }
            if dm.dmBitsPerPel != 0 && dm.dmBitsPerPel < 32 {
                continue;
            }
            raw.push(DisplayModeEntry {
                width: dm.dmPelsWidth,
                height: dm.dmPelsHeight,
                refresh_hz: normalize_devmode_hz(dm.dmDisplayFrequency),
            });
        }
        normalize_display_modes(&raw, current)
    }

    pub fn apply_resolution_safe(
        device_name: &str,
        width: u32,
        height: u32,
        refresh_hz: Option<u32>,
    ) -> Result<DisplayModeEntry, (DisplayModeErrorCode, String)> {
        let wide = to_wide_null(device_name);
        let current = get_current_mode(device_name).ok();
        let mut best_dm: Option<DEVMODEW> = None;

        for mode_num in 0u32..2048 {
            let mut dm = DEVMODEW {
                dmSize: std::mem::size_of::<DEVMODEW>() as u16,
                ..Default::default()
            };
            let ok = unsafe {
                EnumDisplaySettingsExW(
                    PCWSTR(wide.as_ptr()),
                    ENUM_DISPLAY_SETTINGS_MODE(mode_num),
                    &mut dm,
                    Default::default(),
                )
            }
            .as_bool();
            if !ok {
                break;
            }
            if dm.dmBitsPerPel != 0 && dm.dmBitsPerPel < 32 {
                continue;
            }
            if dm.dmPelsWidth != width || dm.dmPelsHeight != height {
                continue;
            }
            let norm_hz = normalize_devmode_hz(dm.dmDisplayFrequency);
            if let Some(wanted_hz) = refresh_hz {
                if norm_hz == wanted_hz {
                    best_dm = Some(dm);
                    break;
                }
            } else {
                let replace = match best_dm {
                    None => true,
                    Some(prev) => {
                        let prev_hz = normalize_devmode_hz(prev.dmDisplayFrequency);
                        let cur_hz = current.map(|c| c.refresh_hz);
                        if cur_hz == Some(norm_hz) && cur_hz != Some(prev_hz) {
                            true
                        } else if cur_hz == Some(prev_hz) {
                            false
                        } else {
                            norm_hz > prev_hz
                        }
                    }
                };
                if replace {
                    best_dm = Some(dm);
                }
            }
        }

        let Some(mut candidate) = best_dm else {
            return Err((
                DisplayModeErrorCode::UnsupportedMode,
                format!(
                    "Resolution {width}×{height}{} is not supported by {device_name}.",
                    refresh_hz
                        .map(|hz| format!("@{hz}Hz"))
                        .unwrap_or_default()
                ),
            ));
        };

        candidate.dmFields = DM_PELSWIDTH | DM_PELSHEIGHT | DM_DISPLAYFREQUENCY;

        // 1. Dry-run validate with CDS_TEST before touching the active desktop mode.
        let test_res = unsafe {
            ChangeDisplaySettingsExW(
                PCWSTR(wide.as_ptr()),
                Some(&candidate),
                None,
                CDS_TEST,
                None,
            )
        };
        if test_res != DISP_CHANGE_SUCCESSFUL {
            return Err((
                DisplayModeErrorCode::UnsupportedMode,
                format!(
                    "Windows rejected display mode {width}×{height}@{}Hz during validation (code {}).",
                    candidate.dmDisplayFrequency, test_res.0
                ),
            ));
        }

        // 2. Apply dynamically with non-registry flags (`CDS_TYPE(0)`) so a host reboot or power
        //    loss NEVER leaves behind a permanent bad registry display mode.
        let apply_res = unsafe {
            ChangeDisplaySettingsExW(
                PCWSTR(wide.as_ptr()),
                Some(&candidate),
                None,
                CDS_TYPE(0),
                None,
            )
        };
        if apply_res != DISP_CHANGE_SUCCESSFUL {
            return Err((
                DisplayModeErrorCode::OsFailed,
                format!(
                    "ChangeDisplaySettingsExW failed for {width}×{height}@{}Hz (code {}).",
                    candidate.dmDisplayFrequency, apply_res.0
                ),
            ));
        }

        Ok(get_current_mode(device_name).unwrap_or(DisplayModeEntry {
            width: candidate.dmPelsWidth,
            height: candidate.dmPelsHeight,
            refresh_hz: normalize_devmode_hz(candidate.dmDisplayFrequency).clamp(24, 360),
        }))
    }

    fn find_display_config_source(device_name: &str) -> Option<(LUID, u32)> {
        let mut paths = Vec::new();
        for _attempt in 0..3 {
            let mut path_count = 0u32;
            let mut mode_count = 0u32;
            let err = unsafe {
                GetDisplayConfigBufferSizes(
                    QDC_ONLY_ACTIVE_PATHS,
                    &mut path_count,
                    &mut mode_count,
                )
            };
            if err.0 != 0 || path_count == 0 {
                return None;
            }
            paths.resize(path_count as usize, DISPLAYCONFIG_PATH_INFO::default());
            let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); mode_count as usize];
            let err = unsafe {
                QueryDisplayConfig(
                    QDC_ONLY_ACTIVE_PATHS,
                    &mut path_count,
                    paths.as_mut_ptr(),
                    &mut mode_count,
                    modes.as_mut_ptr(),
                    None,
                )
            };
            if err == ERROR_INSUFFICIENT_BUFFER {
                continue;
            }
            if err.0 != 0 {
                return None;
            }
            paths.truncate(path_count as usize);
            break;
        }

        for path in paths {
            let mut src_name = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
                header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                    r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                    size: std::mem::size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32,
                    adapterId: path.sourceInfo.adapterId,
                    id: path.sourceInfo.id,
                },
                viewGdiDeviceName: [0u16; 32],
            };
            let rc = unsafe { DisplayConfigGetDeviceInfo(&mut src_name.header) };
            if rc == 0 {
                let gdi_name = wide_buf_to_string(&src_name.viewGdiDeviceName);
                if gdi_name.eq_ignore_ascii_case(device_name) {
                    return Some((path.sourceInfo.adapterId, path.sourceInfo.id));
                }
            }
        }
        None
    }

    fn query_dpi_scale_info(adapter_id: LUID, source_id: u32) -> Option<(i32, i32, i32)> {
        let mut req = DisplayConfigSourceDpiScaleGet {
            header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_TYPE(DISPLAYCONFIG_DEVICE_INFO_GET_DPI_SCALE),
                size: std::mem::size_of::<DisplayConfigSourceDpiScaleGet>() as u32,
                adapterId: adapter_id,
                id: source_id,
            },
            min_scale_rel: 0,
            cur_scale_rel: 0,
            max_scale_rel: 0,
        };
        let rc = unsafe { DisplayConfigGetDeviceInfo(&mut req.header) };
        if rc != 0 {
            return None;
        }
        // Validate only the invariant bounds on `[min_scale_rel, max_scale_rel]` — immediately
        // after downscaling a HiDPI display (e.g. 4K@250% -> 1080p), Windows can transiently
        // report `cur_scale_rel > max_scale_rel` while still allowing `SET_DPI_SCALE` to clamp it!
        let max_neg_min = -(DPI_SCALE_VALUES.len() as i32 - 1);
        if req.min_scale_rel > 0
            || req.min_scale_rel < max_neg_min
            || req.max_scale_rel < req.min_scale_rel
        {
            return None;
        }
        Some((req.min_scale_rel, req.cur_scale_rel, req.max_scale_rel))
    }

    fn get_dpi_scale_pct_for_source(adapter_id: LUID, source_id: u32) -> Option<u32> {
        let (min_rel, cur_rel, _max_rel) = query_dpi_scale_info(adapter_id, source_id)?;
        let rec_idx = min_rel.checked_neg()?;
        let cur_idx = usize::try_from(rec_idx.checked_add(cur_rel)?).ok()?;
        DPI_SCALE_VALUES.get(cur_idx).copied()
    }

    pub fn get_dpi_scale_pct(device_name: &str) -> Option<u32> {
        let (adapter_id, source_id) = find_display_config_source(device_name)?;
        get_dpi_scale_pct_for_source(adapter_id, source_id)
    }

    pub fn set_dpi_scale_pct(device_name: &str, target_pct: u32) -> Result<u32, String> {
        let target_idx = DPI_SCALE_VALUES
            .iter()
            .position(|&v| v == target_pct)
            .ok_or_else(|| format!("Unsupported DPI scale {target_pct}%."))?;
        let (adapter_id, source_id) = find_display_config_source(device_name)
            .ok_or_else(|| format!("DisplayConfig source not found for {device_name}."))?;
        let (min_rel, _cur_rel, max_rel) = query_dpi_scale_info(adapter_id, source_id)
            .ok_or_else(|| "Windows DisplayConfig DPI scaling is unavailable for this display.".to_string())?;

        let rec_idx = min_rel
            .checked_neg()
            .ok_or_else(|| "Invalid DisplayConfig DPI scale range reported by Windows.".to_string())?;
        let target_rel = (target_idx as i32)
            .checked_sub(rec_idx)
            .ok_or_else(|| "DPI scale offset overflow.".to_string())?;
        if target_rel < min_rel || target_rel > max_rel {
            let max_idx = rec_idx
                .checked_add(max_rel)
                .and_then(|v| usize::try_from(v).ok())
                .and_then(|i| DPI_SCALE_VALUES.get(i).copied())
                .unwrap_or(200);
            return Err(format!(
                "DPI scale {target_pct}% exceeds this monitor's supported range (100%..={max_idx}%)."
            ));
        }

        let req = DisplayConfigSourceDpiScaleSet {
            header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_TYPE(DISPLAYCONFIG_DEVICE_INFO_SET_DPI_SCALE),
                size: std::mem::size_of::<DisplayConfigSourceDpiScaleSet>() as u32,
                adapterId: adapter_id,
                id: source_id,
            },
            scale_rel: target_rel,
        };
        let rc = unsafe { DisplayConfigSetDeviceInfo(&req.header) };
        if rc != 0 {
            return Err(format!(
                "DisplayConfigSetDeviceInfo failed setting {target_pct}% DPI (code {rc})."
            ));
        }
        Ok(get_dpi_scale_pct_for_source(adapter_id, source_id).unwrap_or(target_pct))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vdd_classifier_recognizes_known_virtual_drivers_and_ignores_physical_gpus() {
        assert_eq!(
            classify_vdd_adapter_name("Virtual Display Driver", "ROOT\\MTTVDD\\0000"),
            Some("Virtual Display Driver (VDD)")
        );
        assert_eq!(
            classify_vdd_adapter_name("IddSampleDriver Device HDR", "MTT\\IDD"),
            Some("Virtual Display Driver (VDD)")
        );
        assert_eq!(
            classify_vdd_adapter_name("SudoMaker Virtual Display Adapter", "ROOT\\SUDOVDA\\0000"),
            Some("Virtual Display Adapter")
        );
        assert_eq!(
            classify_vdd_adapter_name("Virtual Display Driver by MTT", "ROOT\\VDD\\0000"),
            Some("Virtual Display Driver (VDD)")
        );
        assert_eq!(
            classify_vdd_adapter_name("Parsec Virtual Display Adapter", "ROOT\\PARSEC\\VDD"),
            Some("Parsec Virtual Display")
        );
        assert_eq!(
            classify_vdd_adapter_name("Generic UMDF Indirect Display", "ROOT\\IDD\\0001"),
            Some("Indirect Display Driver")
        );
        assert_eq!(
            classify_vdd_adapter_name("NVIDIA GeForce RTX 4080", "PCI\\VEN_10DE&DEV_2704"),
            None
        );
        assert_eq!(
            classify_vdd_adapter_name("AMD Radeon RX 7900 XTX", "PCI\\VEN_1002&DEV_744C"),
            None
        );
        assert_eq!(
            classify_vdd_adapter_name("Intel(R) UHD Graphics 770", "PCI\\VEN_8086&DEV_4680"),
            None
        );
        assert_eq!(
            classify_vdd_adapter_name("Microsoft Basic Display Adapter", ""),
            None
        );
        assert_eq!(
            classify_vdd_adapter_name("Microsoft Remote Display Adapter", ""),
            None
        );
    }

    #[test]
    fn normalize_display_modes_deduplicates_filters_and_prioritizes_standard_modes() {
        let mut raw = vec![
            DisplayModeEntry { width: 640, height: 480, refresh_hz: 60 }, // too small -> filtered
            DisplayModeEntry { width: 1920, height: 1080, refresh_hz: 30 },
            DisplayModeEntry { width: 1920, height: 1080, refresh_hz: 144 },
            DisplayModeEntry { width: 1920, height: 1080, refresh_hz: 60 },
            DisplayModeEntry { width: 2560, height: 1440, refresh_hz: 120 },
            DisplayModeEntry { width: 9000, height: 5000, refresh_hz: 60 }, // too large -> filtered
        ];
        // Add 40 exotic resolutions to trigger truncation prioritization
        for i in 0..40u32 {
            raw.push(DisplayModeEntry {
                width: 1000 + i * 20,
                height: 700 + i * 10,
                refresh_hz: 60,
            });
        }
        let current = Some(DisplayModeEntry {
            width: 1360,
            height: 768,
            refresh_hz: 60,
        });
        let out = normalize_display_modes(&raw, current);
        assert_eq!(out.len(), MAX_DISPLAY_MODES_PER_RESPONSE);
        // 1920x1080 kept at highest refresh (144 Hz) and prioritized despite 40 exotic entries
        let fhd = out.iter().find(|m| m.width == 1920 && m.height == 1080).unwrap();
        assert_eq!(fhd.refresh_hz, 144);
        // Current mode preserved
        assert!(out.iter().any(|m| m.width == 1360 && m.height == 768));
        // Sorted descending by pixel count
        for win in out.windows(2) {
            let p0 = u64::from(win[0].width) * u64::from(win[0].height);
            let p1 = u64::from(win[1].width) * u64::from(win[1].height);
            assert!(p0 >= p1);
        }
    }

    #[test]
    fn tracker_preserves_true_baseline_across_chained_resizes_and_handles_confirm_timeout() {
        let mut tracker = DisplayResizeTracker::default();
        let orig = DisplayModeEntry { width: 2560, height: 1440, refresh_hz: 144 };
        let fhd = DisplayModeEntry { width: 1920, height: 1080, refresh_hz: 60 };
        let hd = DisplayModeEntry { width: 1280, height: 720, refresh_hz: 60 };

        // 1. First resize: creates baseline = 2560x1440 @ 125%
        let gen1 = tracker.record_apply(r"\\.\DISPLAY1", 0, orig, Some(125), true);
        assert!(tracker.is_modified(r"\\.\DISPLAY1"));
        assert!(tracker.is_awaiting_confirm(r"\\.\DISPLAY1"));
        assert_eq!(tracker.baseline_for(r"\\.\DISPLAY1").unwrap().mode, orig);

        // 2. Confirm first resize: pending cleared, baseline retained
        assert!(tracker.confirm(r"\\.\DISPLAY1"));
        assert!(!tracker.is_awaiting_confirm(r"\\.\DISPLAY1"));
        assert!(tracker.is_modified(r"\\.\DISPLAY1"));
        // Stale timer gen1 becomes a no-op
        assert!(tracker.take_expired_pending(r"\\.\DISPLAY1", gen1).is_none());

        // 3. Second resize (1920x1080 -> 1280x720): baseline MUST STILL be 2560x1440!
        let gen2 = tracker.record_apply(r"\\.\DISPLAY1", 0, fhd, Some(100), true);
        assert_eq!(tracker.baseline_for(r"\\.\DISPLAY1").unwrap().mode, orig);
        assert_eq!(tracker.baseline_for(r"\\.\DISPLAY1").unwrap().dpi_scale_pct, Some(125));

        // 4. Third resize while gen2 is STILL unconfirmed: revert target MUST remain fhd (last confirmed), not hd!
        let gen3 = tracker.record_apply(r"\\.\DISPLAY1", 0, hd, Some(100), true);
        assert!(tracker.take_expired_pending(r"\\.\DISPLAY1", gen2).is_none());
        let expired = tracker
            .take_expired_pending(r"\\.\DISPLAY1", gen3)
            .expect("gen3 should expire");
        assert_eq!(expired.revert_mode, fhd);
        assert_eq!(expired.revert_dpi_scale_pct, Some(100));
        // Baseline still preserved because earlier resize was confirmed!
        assert!(tracker.is_modified(r"\\.\DISPLAY1"));
        assert_eq!(tracker.baseline_for(r"\\.\DISPLAY1").unwrap().mode, orig);

        // 5. Disconnect auto-restore restores the true original 2560x1440 @ 125%
        let restores = tracker.take_disconnect_restores(false);
        assert_eq!(restores.len(), 1);
        assert_eq!(restores[0].mode, orig);
        assert_eq!(restores[0].dpi_scale_pct, Some(125));
        assert!(!tracker.is_modified(r"\\.\DISPLAY1"));
    }

    #[test]
    fn tracker_disconnect_reverts_unconfirmed_change_even_when_auto_restore_is_false() {
        let mut tracker = DisplayResizeTracker::default();
        let orig = DisplayModeEntry { width: 1920, height: 1080, refresh_hz: 60 };
        let _gen1 = tracker.record_apply(r"\\.\DISPLAY1", 0, orig, Some(100), false);
        let restores = tracker.take_disconnect_restores(false);
        assert_eq!(restores.len(), 1);
        assert_eq!(restores[0].mode, orig);
        assert!(!tracker.is_modified(r"\\.\DISPLAY1"));
    }

    #[test]
    fn tracker_first_resize_timeout_clears_baseline_cleanly() {
        let mut tracker = DisplayResizeTracker::default();
        let orig = DisplayModeEntry { width: 1920, height: 1080, refresh_hz: 60 };
        let gen1 = tracker.record_apply(r"\\.\DISPLAY1", 0, orig, Some(100), true);
        let expired = tracker
            .take_expired_pending(r"\\.\DISPLAY1", gen1)
            .expect("should expire");
        assert_eq!(expired.revert_mode, orig);
        assert!(!tracker.is_modified(r"\\.\DISPLAY1"));
        assert!(!tracker.is_awaiting_confirm(r"\\.\DISPLAY1"));
    }

    #[test]
    fn tracker_revert_pending_on_chained_resize_preserves_original_baseline() {
        let mut tracker = DisplayResizeTracker::default();
        let orig = DisplayModeEntry { width: 2560, height: 1440, refresh_hz: 144 };
        let fhd = DisplayModeEntry { width: 1920, height: 1080, refresh_hz: 60 };

        let _g1 = tracker.record_apply(r"\\.\DISPLAY1", 0, orig, Some(125), true);
        assert!(tracker.confirm(r"\\.\DISPLAY1"));
        let _g2 = tracker.record_apply(r"\\.\DISPLAY1", 0, fhd, Some(100), true);
        let reverted = tracker
            .take_pending_revert(r"\\.\DISPLAY1")
            .expect("pending change should revert");
        assert_eq!(reverted.revert_mode, fhd);
        assert_eq!(reverted.revert_dpi_scale_pct, Some(100));
        assert!(!tracker.is_awaiting_confirm(r"\\.\DISPLAY1"));
        // Pre-session baseline 2560x1440 must remain intact for RestoreOriginal / disconnect!
        assert!(tracker.is_modified(r"\\.\DISPLAY1"));
        assert_eq!(tracker.baseline_for(r"\\.\DISPLAY1").unwrap().mode, orig);
    }

    #[test]
    fn tracker_defers_auto_restore_flag_until_confirm_and_dpi_restore_covers_4k_scales() {
        let mut tracker = DisplayResizeTracker::default();
        let orig = DisplayModeEntry { width: 3840, height: 2160, refresh_hz: 60 };
        let fhd = DisplayModeEntry { width: 1920, height: 1080, refresh_hz: 60 };

        // 1. Confirm first resize with auto_restore = true and 4K 250% DPI baseline
        let _g1 = tracker.record_apply(r"\\.\DISPLAY1", 0, orig, Some(250), true);
        assert!(tracker.confirm(r"\\.\DISPLAY1"));
        assert!(tracker.baseline_for(r"\\.\DISPLAY1").unwrap().auto_restore_on_disconnect);

        // 2. Apply second resize with auto_restore = false, then REVERT it before confirmation:
        // baseline's confirmed `auto_restore_on_disconnect` MUST remain `true`!
        let _g2 = tracker.record_apply(r"\\.\DISPLAY1", 0, fhd, Some(100), false);
        let _ = tracker
            .take_pending_revert(r"\\.\DISPLAY1")
            .expect("pending revert");
        assert!(
            tracker.baseline_for(r"\\.\DISPLAY1").unwrap().auto_restore_on_disconnect,
            "reverted unconfirmed resize must NOT clobber confirmed baseline auto_restore"
        );

        // 3. Apply again with auto_restore = false and CONFIRM: now baseline updates to false
        let _g3 = tracker.record_apply(r"\\.\DISPLAY1", 0, fhd, Some(100), false);
        assert!(tracker.confirm(r"\\.\DISPLAY1"));
        assert!(!tracker.baseline_for(r"\\.\DISPLAY1").unwrap().auto_restore_on_disconnect);

        // 4. Windows DisplayConfig restore table supports 4K scales (225%/250%/300%) while
        // inbound ApplyMode presets remain cleanly bounded to 100..=200%.
        assert!(DPI_SCALE_VALUES.contains(&225));
        assert!(DPI_SCALE_VALUES.contains(&250));
        assert!(DPI_SCALE_VALUES.contains(&300));
        assert_eq!(SUPPORTED_DPI_SCALE_PRESETS, [100, 125, 150, 175, 200]);
    }

    #[test]
    fn abandon_expired_pending_forces_auto_restore_and_failed_disconnect_baseline_requeues() {
        let mut tracker = DisplayResizeTracker::default();
        let orig = DisplayModeEntry { width: 2560, height: 1440, refresh_hz: 60 };
        let fhd = DisplayModeEntry { width: 1920, height: 1080, refresh_hz: 60 };

        // First unconfirmed resize with `auto_restore = false` fails timeout revert under UAC:
        // abandoning the expired pending confirmation MUST force `auto_restore_on_disconnect = true`
        // so disconnecting still recovers the monitor instead of stranding it.
        let g1 = tracker.record_apply(r"\\.\DISPLAY1", 0, orig, Some(150), false);
        assert!(!tracker.abandon_expired_pending_force_auto_restore(r"\\.\DISPLAY1", g1 + 99));
        assert!(tracker.is_awaiting_confirm(r"\\.\DISPLAY1"));
        assert!(tracker.abandon_expired_pending_force_auto_restore(r"\\.\DISPLAY1", g1));
        assert!(!tracker.is_awaiting_confirm(r"\\.\DISPLAY1"));
        assert!(tracker.baseline_for(r"\\.\DISPLAY1").unwrap().auto_restore_on_disconnect);

        // Chained unconfirmed resize (`auto_restore = false`) on top of confirmed `auto_restore = true`:
        let g2 = tracker.record_apply(r"\\.\DISPLAY1", 0, fhd, Some(100), false);
        assert!(tracker.abandon_expired_pending_force_auto_restore(r"\\.\DISPLAY1", g2));
        assert!(tracker.baseline_for(r"\\.\DISPLAY1").unwrap().auto_restore_on_disconnect);

        // Disconnect takes the baseline; if OS restore fails transiently, re-inserting preserves recovery.
        let targets = tracker.take_disconnect_restores(false);
        assert_eq!(targets.len(), 1);
        assert_eq!(targets[0].mode, orig);
        assert!(!tracker.is_modified(r"\\.\DISPLAY1"));

        tracker.restore_failed_disconnect_baseline(targets.into_iter().next().unwrap());
        assert!(tracker.is_modified(r"\\.\DISPLAY1"));
        assert_eq!(tracker.baseline_for(r"\\.\DISPLAY1").unwrap().mode, orig);
        assert!(tracker.baseline_for(r"\\.\DISPLAY1").unwrap().auto_restore_on_disconnect);
    }

    #[test]
    fn display_mode_change_guard_marks_change_active_and_recent() {
        let guard = DisplayModeChangeGuard::enter();
        assert!(is_display_mode_change_recent());
        drop(guard);
        assert!(
            is_display_mode_change_recent(),
            "should remain recent during post-change DXGI settle window"
        );
    }
}
