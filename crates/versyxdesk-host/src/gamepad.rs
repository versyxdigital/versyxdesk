//! Opt-in virtual Xbox 360 gamepad injection (`0x3E GamepadEvent` / `0x4C GamepadStatus`) via
//! runtime-detected ViGEmBus driver IOCTLs (zero hard driver or external C/C++ dependency).
//!
//! Security & resource invariants:
//! - Strictly opt-in (`allow_gamepad = false` by default), primary Owner-only, and human-only
//!   (never exposed on MCP or autonomous AI tools).
//! - Opens ZERO bus handles and spawns ZERO background threads when idle or when ViGEmBus is
//!   absent (0.0% idle CPU).
//! - Reserves slots atomically (`Vacant` / `Plugging` / `Active`) before blocking IOCTLs so
//!   concurrent slot claims, disconnects, and policy toggles can never unplug another client's
//!   controller, orphan notification threads, or leave zombie devices plugged in.
//! - Always sends a neutral zeroed report before unplugging any slot on client disconnect,
//!   `allow_gamepad` toggle-off, `allow_input` toggle-off, or host shutdown.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use versyxdesk_core::desktop::native_proto::{
    GAMEPAD_BUTTONS_VALID_MASK, GamepadDriverState, GamepadErrorCode, GamepadEventPayload,
    GamepadStatusKind, GamepadStatusPayload, MAX_GAMEPAD_SLOTS,
};

/// Minimum interval between forwarded non-zero rumble notifications per slot (~30 Hz).
/// Motor-stop `(0, 0)` after active rumble always bypasses this cooldown immediately.
const RUMBLE_COALESCE_INTERVAL: Duration = Duration::from_millis(33);
/// Per-client minimum interval between error-bearing `0x4C GamepadStatus` frames (1 / 2s).
const ERROR_STATUS_THROTTLE: Duration = Duration::from_secs(2);

/// ViGEmBus protocol compatibility version (`VIGEM_COMMON_VERSION` from `ViGEm/km/BusShared.h`).
pub const VIGEM_COMMON_VERSION: u32 = 0x0001;
/// ViGEm target type for wired Microsoft Xbox 360 Controller (`VIGEM_TARGET_TYPE::Xbox360Wired`).
pub const VIGEM_TARGET_XBOX360_WIRED: u32 = 0;

/// Windows `FILE_DEVICE_BUS_EXTENDER` (`0x0000002A`) used by `ViGEmBus` (`FILE_DEVICE_BUSENUM`).
const FILE_DEVICE_BUS_EXTENDER: u32 = 0x0000_002A;
const METHOD_BUFFERED: u32 = 0;
const FILE_READ_DATA: u32 = 0x0001;
const FILE_WRITE_DATA: u32 = 0x0002;
const IOCTL_VIGEM_BASE: u32 = 0x801;

const fn ctl_code(device_type: u32, function: u32, method: u32, access: u32) -> u32 {
    (device_type << 16) | (access << 14) | (function << 2) | method
}

pub const IOCTL_VIGEM_PLUGIN_TARGET: u32 = ctl_code(
    FILE_DEVICE_BUS_EXTENDER,
    IOCTL_VIGEM_BASE,
    METHOD_BUFFERED,
    FILE_WRITE_DATA,
);
pub const IOCTL_VIGEM_UNPLUG_TARGET: u32 = ctl_code(
    FILE_DEVICE_BUS_EXTENDER,
    IOCTL_VIGEM_BASE + 0x001,
    METHOD_BUFFERED,
    FILE_WRITE_DATA,
);
pub const IOCTL_VIGEM_CHECK_VERSION: u32 = ctl_code(
    FILE_DEVICE_BUS_EXTENDER,
    IOCTL_VIGEM_BASE + 0x002,
    METHOD_BUFFERED,
    FILE_WRITE_DATA,
);
pub const IOCTL_VIGEM_WAIT_DEVICE_READY: u32 = ctl_code(
    FILE_DEVICE_BUS_EXTENDER,
    IOCTL_VIGEM_BASE + 0x003,
    METHOD_BUFFERED,
    FILE_WRITE_DATA,
);
pub const IOCTL_XUSB_REQUEST_NOTIFICATION: u32 = ctl_code(
    FILE_DEVICE_BUS_EXTENDER,
    IOCTL_VIGEM_BASE + 0x200,
    METHOD_BUFFERED,
    FILE_READ_DATA | FILE_WRITE_DATA,
);
pub const IOCTL_XUSB_SUBMIT_REPORT: u32 = ctl_code(
    FILE_DEVICE_BUS_EXTENDER,
    IOCTL_VIGEM_BASE + 0x201,
    METHOD_BUFFERED,
    FILE_WRITE_DATA,
);

/// `VIGEM_CHECK_VERSION` (`ViGEm/km/BusShared.h`).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VigemCheckVersion {
    pub size: u32,
    pub version: u32,
}

/// `VIGEM_PLUGIN_TARGET` (`ViGEm/km/BusShared.h`).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VigemPluginTarget {
    pub size: u32,
    pub serial_no: u32,
    pub target_type: u32,
    pub vendor_id: u16,
    pub product_id: u16,
}

/// `VIGEM_UNPLUG_TARGET` (`ViGEm/km/BusShared.h`).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VigemUnplugTarget {
    pub size: u32,
    pub serial_no: u32,
}

/// `VIGEM_WAIT_DEVICE_READY` (`ViGEm/km/BusShared.h`, ViGEmBus v1.17+).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VigemWaitDeviceReady {
    pub size: u32,
    pub serial_no: u32,
}

/// `XUSB_REPORT` (`ViGEm/Common.h`, `XINPUT_GAMEPAD`-compatible).
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct XusbReport {
    pub w_buttons: u16,
    pub b_left_trigger: u8,
    pub b_right_trigger: u8,
    pub s_thumb_lx: i16,
    pub s_thumb_ly: i16,
    pub s_thumb_rx: i16,
    pub s_thumb_ry: i16,
}

impl XusbReport {
    pub fn from_gamepad_event(ev: &GamepadEventPayload) -> Self {
        Self {
            w_buttons: ev.buttons & GAMEPAD_BUTTONS_VALID_MASK,
            b_left_trigger: ev.left_trigger,
            b_right_trigger: ev.right_trigger,
            s_thumb_lx: ev.thumb_lx,
            s_thumb_ly: ev.thumb_ly,
            s_thumb_rx: ev.thumb_rx,
            s_thumb_ry: ev.thumb_ry,
        }
    }
}

/// `XUSB_SUBMIT_REPORT` (`ViGEm/km/BusShared.h`).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct XusbSubmitReport {
    pub size: u32,
    pub serial_no: u32,
    pub report: XusbReport,
}

/// `XUSB_REQUEST_NOTIFICATION` (`ViGEm/km/BusShared.h`).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct XusbRequestNotification {
    pub size: u32,
    pub serial_no: u32,
    pub large_motor: u8,
    pub small_motor: u8,
    pub led_number: u8,
}

/// Callback invoked by a backend whenever a game updates XInput vibration motors or LED slot index
/// for a plugged virtual Xbox 360 controller.
pub type RumbleCallback = Arc<dyn Fn(u8, u8, u8) + Send + Sync>;

/// Sink delivering coalesced `0x4C GamepadStatus` rumble updates back to the owning client's
/// Control lane (`(client_id, payload)`).
pub type RumbleStatusSink = Arc<dyn Fn(u64, GamepadStatusPayload) + Send + Sync>;

/// Abstraction over the Windows ViGEmBus kernel interface so `GamepadManager` policy, slot
/// ownership, concurrency/cancellation, rumble coalescing, and teardown are exhaustively
/// unit-tested without kernel drivers.
pub trait GamepadBackend: Send + Sync {
    /// Probes whether a compatible ViGEmBus driver (`VIGEM_COMMON_VERSION`) is installed and
    /// reachable. Never leaves open handles or threads behind.
    fn probe_driver(&self) -> bool;

    /// Plugs in a virtual wired Xbox 360 controller with `serial_no` (`1..=4`) and registers
    /// `on_rumble(large_motor, small_motor, led_number)`. Must reject duplicate/in-flight serials.
    fn plugin_x360(&self, serial_no: u32, on_rumble: RumbleCallback) -> Result<(), String>;

    /// Submits an `XUSB_REPORT` for an already-plugged virtual Xbox 360 controller.
    fn submit_x360_report(&self, serial_no: u32, report: XusbReport) -> Result<(), String>;

    /// Unplugs `serial_no` cleanly (sending a neutral report first and stopping its notification
    /// worker before closing the target).
    fn unplug_x360(&self, serial_no: u32);
}

#[derive(Debug)]
struct SlotOwner {
    client_id: u64,
    serial_no: u32,
    last_rumble_sent_at: Option<Instant>,
    last_rumble: (u8, u8),
    last_led: Option<u8>,
}

#[derive(Debug, Default)]
enum SlotEntry {
    #[default]
    Vacant,
    Plugging {
        client_id: u64,
        serial_no: u32,
        cancelled: bool,
    },
    Active(SlotOwner),
}

#[derive(Default)]
struct ManagerInner {
    slots: [SlotEntry; MAX_GAMEPAD_SLOTS as usize],
    last_error_by_client: HashMap<u64, Instant>,
    rumble_sink: Option<RumbleStatusSink>,
}

/// Thread-safe coordinator enforcing per-client virtual gamepad ownership (`slots 0..=3`),
/// atomic 3-state slot reservation (`Vacant`/`Plugging`/`Active`), opt-in
/// `allow_gamepad && allow_input` policy gating, 30 Hz rumble coalescing, 1/2s error throttling,
/// and unconditional neutral-report + unplug cleanup on disconnect or policy disable.
pub struct GamepadManager {
    backend: Arc<dyn GamepadBackend>,
    inner: Mutex<ManagerInner>,
    active_count: AtomicU32,
    driver_available: AtomicBool,
}

impl GamepadManager {
    pub fn new() -> Arc<Self> {
        let backend: Arc<dyn GamepadBackend> = {
            #[cfg(target_os = "windows")]
            {
                Arc::new(win_vigem::WinViGEmBackend::new())
            }
            #[cfg(not(target_os = "windows"))]
            {
                Arc::new(NoopGamepadBackend)
            }
        };
        Self::with_backend(backend)
    }

    pub fn with_backend(backend: Arc<dyn GamepadBackend>) -> Arc<Self> {
        let available = backend.probe_driver();
        Arc::new(Self {
            backend,
            inner: Mutex::new(ManagerInner::default()),
            active_count: AtomicU32::new(0),
            driver_available: AtomicBool::new(available),
        })
    }

    /// Registers the callback that forwards coalesced rumble/LED updates to owning clients.
    pub fn set_rumble_sink(&self, sink: RumbleStatusSink) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.rumble_sink = Some(sink);
    }

    /// Re-probes the underlying ViGEmBus driver and refreshes the cached availability flag.
    pub fn refresh_driver_available(&self) -> bool {
        let avail = self.backend.probe_driver();
        self.driver_available.store(avail, Ordering::SeqCst);
        avail
    }

    pub fn driver_available(&self) -> bool {
        self.driver_available.load(Ordering::Acquire)
    }

    pub fn driver_state(&self) -> GamepadDriverState {
        if self.driver_available() {
            GamepadDriverState::Ready
        } else {
            GamepadDriverState::NotInstalled
        }
    }

    pub fn active_count(&self) -> u32 {
        self.active_count.load(Ordering::Acquire)
    }

    pub fn active_slots_mask(&self) -> u8 {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        compute_slots_mask(&inner.slots)
    }

    /// Builds a snapshot `0x4C GamepadStatus` policy payload (e.g. on live policy toggles).
    pub fn build_status_payload(
        &self,
        allowed: bool,
        message: Option<String>,
        code: Option<GamepadErrorCode>,
    ) -> GamepadStatusPayload {
        GamepadStatusPayload {
            kind: if code.is_some() {
                GamepadStatusKind::Error
            } else {
                GamepadStatusKind::Policy
            },
            allowed,
            driver_state: self.driver_state(),
            slot: None,
            connected: false,
            active_slots_mask: self.active_slots_mask(),
            led_number: None,
            large_motor: 0,
            small_motor: 0,
            code,
            message,
        }
        .sanitized()
    }

    /// Handles an inbound `0x3E GamepadEvent` from a primary Owner-authenticated human client.
    ///
    /// Live atomic flags (`session_alive`, `allow_gamepad`, `allow_input`) are re-checked while
    /// holding `self.inner` immediately before transitioning `Vacant -> Plugging` or submitting a
    /// report, forming an airtight happens-before fence with `unplug_client` and `unplug_all` so
    /// stale buffered worker commands can never plug a zombie controller after disconnect or
    /// policy disable.
    ///
    /// Returns `Some(GamepadStatusPayload)` only on slot attach/detach transitions (`SlotState`)
    /// or throttled errors (`Error`, `<= 1 / 2s` per client) so 60–120 Hz steady-state reports
    /// produce zero control-plane amplification.
    pub fn handle_event(
        self: &Arc<Self>,
        client_id: u64,
        session_alive: &AtomicBool,
        allow_gamepad: &AtomicBool,
        allow_input: &AtomicBool,
        ev: GamepadEventPayload,
        now: Instant,
    ) -> Option<GamepadStatusPayload> {
        if !session_alive.load(Ordering::SeqCst) {
            return None;
        }
        let live_gp = allow_gamepad.load(Ordering::SeqCst);
        let live_in = allow_input.load(Ordering::SeqCst);
        let effective_allowed = live_gp && live_in;
        let clean = match ev.validated() {
            Ok(c) => c,
            Err(err) => {
                return self.throttled_error(
                    client_id,
                    effective_allowed,
                    None,
                    GamepadErrorCode::IoError,
                    err,
                    now,
                );
            }
        };

        if !effective_allowed {
            let reason = if !live_gp {
                "Virtual gamepad injection is disabled on this host.".to_string()
            } else {
                "Remote input is currently disabled on this host.".to_string()
            };
            return self.throttled_error(
                client_id,
                false,
                Some(clean.slot),
                GamepadErrorCode::PolicyDisabled,
                reason,
                now,
            );
        }

        let slot_idx = clean.slot as usize;
        let serial_no = u32::from(clean.slot) + 1;

        if !clean.connected {
            let removed = {
                let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                match &mut inner.slots[slot_idx] {
                    SlotEntry::Active(owner) if owner.client_id == client_id => {
                        let ser = owner.serial_no;
                        inner.slots[slot_idx] = SlotEntry::Vacant;
                        self.active_count
                            .store(count_active_slots(&inner.slots), Ordering::SeqCst);
                        Some((ser, compute_slots_mask(&inner.slots)))
                    }
                    SlotEntry::Plugging {
                        client_id: cid,
                        cancelled,
                        ..
                    } if *cid == client_id => {
                        *cancelled = true;
                        None
                    }
                    _ => None,
                }
            };
            return if let Some((ser, mask)) = removed {
                self.backend.unplug_x360(ser);
                Some(
                    GamepadStatusPayload {
                        kind: GamepadStatusKind::SlotState,
                        allowed: true,
                        driver_state: self.driver_state(),
                        slot: Some(clean.slot),
                        connected: false,
                        active_slots_mask: mask,
                        led_number: None,
                        large_motor: 0,
                        small_motor: 0,
                        code: None,
                        message: Some(format!(
                            "Disconnected virtual gamepad slot {}.",
                            clean.slot
                        )),
                    }
                    .sanitized(),
                )
            } else {
                None
            };
        }

        // `connected == true`: atomically re-verify live `session_alive`/`allow_gamepad`/
        // `allow_input` AND inspect or reserve the slot while holding `self.inner` so any
        // concurrent `unplug_client`/`unplug_all` happens strictly before or after this lock.
        enum SlotAction {
            SessionClosed,
            PolicyDisabled { gamepad_off: bool },
            SubmitExisting,
            ReservedForPlug,
            AlreadyPluggingForSelf,
            Busy,
        }
        let action = {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if !session_alive.load(Ordering::SeqCst) {
                SlotAction::SessionClosed
            } else if !allow_gamepad.load(Ordering::SeqCst) {
                SlotAction::PolicyDisabled { gamepad_off: true }
            } else if !allow_input.load(Ordering::SeqCst) {
                SlotAction::PolicyDisabled { gamepad_off: false }
            } else {
                match &inner.slots[slot_idx] {
                    SlotEntry::Active(owner) if owner.client_id == client_id => {
                        SlotAction::SubmitExisting
                    }
                    SlotEntry::Active(_) => SlotAction::Busy,
                    SlotEntry::Plugging {
                        client_id: cid, ..
                    } if *cid == client_id => SlotAction::AlreadyPluggingForSelf,
                    SlotEntry::Plugging { .. } => SlotAction::Busy,
                    SlotEntry::Vacant => {
                        inner.slots[slot_idx] = SlotEntry::Plugging {
                            client_id,
                            serial_no,
                            cancelled: false,
                        };
                        SlotAction::ReservedForPlug
                    }
                }
            }
        };

        let (newly_plugged, mask_after_plug) = match action {
            SlotAction::SessionClosed | SlotAction::AlreadyPluggingForSelf => return None,
            SlotAction::PolicyDisabled { gamepad_off } => {
                let reason = if gamepad_off {
                    "Virtual gamepad injection is disabled on this host.".to_string()
                } else {
                    "Remote input is currently disabled on this host.".to_string()
                };
                return self.throttled_error(
                    client_id,
                    false,
                    Some(clean.slot),
                    GamepadErrorCode::PolicyDisabled,
                    reason,
                    now,
                );
            }
            SlotAction::SubmitExisting => (false, 0u8),
            SlotAction::Busy => {
                return self.throttled_error(
                    client_id,
                    true,
                    Some(clean.slot),
                    GamepadErrorCode::SlotBusy,
                    format!(
                        "Gamepad slot {} is busy (in use by another connected client).",
                        clean.slot
                    ),
                    now,
                );
            }
            SlotAction::ReservedForPlug => {
                match self.complete_reserved_plug(
                    client_id,
                    clean.slot,
                    serial_no,
                    session_alive,
                    allow_gamepad,
                    allow_input,
                    now,
                ) {
                    Ok(Some(mask)) => (true, mask),
                    Ok(None) => return None, // Cancelled while in flight; cleaned up cleanly.
                    Err(err_status) => return err_status,
                }
            }
        };

        let report = XusbReport::from_gamepad_event(&clean);
        if let Err(err) = self.backend.submit_x360_report(serial_no, report) {
            let _ = self.refresh_driver_available();
            return self.throttled_error(
                client_id,
                true,
                Some(clean.slot),
                GamepadErrorCode::IoError,
                err,
                now,
            );
        }

        if newly_plugged {
            Some(
                GamepadStatusPayload {
                    kind: GamepadStatusKind::SlotState,
                    allowed: true,
                    driver_state: self.driver_state(),
                    slot: Some(clean.slot),
                    connected: true,
                    active_slots_mask: mask_after_plug,
                    led_number: None,
                    large_motor: 0,
                    small_motor: 0,
                    code: None,
                    message: Some(format!(
                        "Connected virtual Xbox 360 gamepad on slot {}.",
                        clean.slot
                    )),
                }
                .sanitized(),
            )
        } else {
            None
        }
    }

    /// Completes a pre-reserved `SlotEntry::Plugging` slot outside `self.inner`, guaranteeing that
    /// any concurrent `unplug_client`/`unplug_all`/`Disconnect` (or live flag drop) that cancelled
    /// the reservation keeps the slot reserved as `Plugging { cancelled: true }` until *after*
    /// `backend.unplug_x360(serial_no)` finishes, then releases it to `Vacant`.
    #[allow(clippy::too_many_arguments)]
    fn complete_reserved_plug(
        self: &Arc<Self>,
        client_id: u64,
        slot: u8,
        serial_no: u32,
        session_alive: &AtomicBool,
        allow_gamepad: &AtomicBool,
        allow_input: &AtomicBool,
        now: Instant,
    ) -> Result<Option<u8>, Option<GamepadStatusPayload>> {
        let slot_idx = slot as usize;

        if !self.driver_available() && !self.refresh_driver_available() {
            self.release_plugging_reservation(slot_idx, client_id, serial_no);
            return Err(self.throttled_error(
                client_id,
                true,
                Some(slot),
                GamepadErrorCode::DriverMissing,
                "ViGEmBus virtual controller driver is not installed on this host.".into(),
                now,
            ));
        }

        let mgr_weak = Arc::downgrade(self);
        let cb: RumbleCallback = Arc::new(move |large, small, led| {
            if let Some(mgr) = mgr_weak.upgrade() {
                mgr.on_backend_rumble(client_id, slot, large, small, led, Instant::now());
            }
        });

        if let Err(err) = self.backend.plugin_x360(serial_no, cb) {
            self.release_plugging_reservation(slot_idx, client_id, serial_no);
            let still_avail = self.refresh_driver_available();
            let code = if still_avail {
                GamepadErrorCode::IoError
            } else {
                GamepadErrorCode::DriverMissing
            };
            return Err(self.throttled_error(client_id, true, Some(slot), code, err, now));
        }

        let activated_mask = {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            match &mut inner.slots[slot_idx] {
                SlotEntry::Plugging {
                    client_id: cid,
                    serial_no: ser,
                    cancelled,
                } if *cid == client_id && *ser == serial_no => {
                    let still_allowed = !*cancelled
                        && session_alive.load(Ordering::SeqCst)
                        && allow_gamepad.load(Ordering::SeqCst)
                        && allow_input.load(Ordering::SeqCst);
                    if still_allowed {
                        inner.slots[slot_idx] = SlotEntry::Active(SlotOwner {
                            client_id,
                            serial_no,
                            last_rumble_sent_at: None,
                            last_rumble: (0, 0),
                            last_led: None,
                        });
                        self.active_count
                            .store(count_active_slots(&inner.slots), Ordering::SeqCst);
                        self.driver_available.store(true, Ordering::SeqCst);
                        Some(compute_slots_mask(&inner.slots))
                    } else {
                        // Keep slot reserved as `Plugging { cancelled: true }` until AFTER
                        // `backend.unplug_x360(serial_no)` finishes so no second client can
                        // claim `serial_no` while teardown is still in flight.
                        *cancelled = true;
                        None
                    }
                }
                _ => None,
            }
        };

        if let Some(mask) = activated_mask {
            Ok(Some(mask))
        } else {
            self.backend.unplug_x360(serial_no);
            self.release_plugging_reservation(slot_idx, client_id, serial_no);
            Ok(None)
        }
    }

    fn release_plugging_reservation(&self, slot_idx: usize, client_id: u64, serial_no: u32) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if matches!(
            inner.slots[slot_idx],
            SlotEntry::Plugging {
                client_id: cid,
                serial_no: ser,
                ..
            } if cid == client_id && ser == serial_no
        ) {
            inner.slots[slot_idx] = SlotEntry::Vacant;
        }
    }

    /// Coalesces backend rumble/LED notifications to `<= 30 Hz` per slot, immediately forwarding
    /// motor-stop `(0, 0)` transitions after active vibration so controllers never stick.
    pub fn on_backend_rumble(
        &self,
        expected_client_id: u64,
        slot: u8,
        large_motor: u8,
        small_motor: u8,
        led_number: u8,
        now: Instant,
    ) {
        let slot_idx = slot as usize;
        if slot_idx >= MAX_GAMEPAD_SLOTS as usize {
            return;
        }
        let led_opt = (led_number < MAX_GAMEPAD_SLOTS).then_some(led_number);

        let emit: Option<(RumbleStatusSink, GamepadStatusPayload)> = {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            let mask = compute_slots_mask(&inner.slots);
            let sink = inner.rumble_sink.clone();
            let SlotEntry::Active(owner) = &mut inner.slots[slot_idx] else {
                return;
            };
            if owner.client_id != expected_client_id {
                return;
            }

            let motors_changed = owner.last_rumble != (large_motor, small_motor);
            let led_changed = led_opt.is_some() && owner.last_led != led_opt;
            if !motors_changed && !led_changed {
                return;
            }

            let is_motor_stop =
                large_motor == 0 && small_motor == 0 && owner.last_rumble != (0, 0);
            let cooldown_ready = owner
                .last_rumble_sent_at
                .is_none_or(|prev| now.saturating_duration_since(prev) >= RUMBLE_COALESCE_INTERVAL);
            if !is_motor_stop && !cooldown_ready {
                return;
            }

            owner.last_rumble = (large_motor, small_motor);
            if led_opt.is_some() {
                owner.last_led = led_opt;
            }
            owner.last_rumble_sent_at = Some(now);

            sink.map(|s| {
                (
                    s,
                    GamepadStatusPayload {
                        kind: GamepadStatusKind::Rumble,
                        allowed: true,
                        driver_state: self.driver_state(),
                        slot: Some(slot),
                        connected: true,
                        active_slots_mask: mask,
                        led_number: owner.last_led,
                        large_motor,
                        small_motor,
                        code: None,
                        message: None,
                    }
                    .sanitized(),
                )
            })
        };

        if let Some((sink, payload)) = emit {
            sink(expected_client_id, payload);
        }
    }

    /// Unplugs every virtual gamepad slot owned by `client_id` (sending neutral zeroed reports
    /// first), cancels any in-flight `Plugging` reservations for `client_id`, and clears
    /// per-client throttle state. Returns the number of active slots unplugged immediately.
    pub fn unplug_client(&self, client_id: u64) -> usize {
        let serials: Vec<u32> = {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            inner.last_error_by_client.remove(&client_id);
            let mut out = Vec::new();
            for slot in &mut inner.slots {
                match slot {
                    SlotEntry::Active(owner) if owner.client_id == client_id => {
                        out.push(owner.serial_no);
                        *slot = SlotEntry::Vacant;
                    }
                    SlotEntry::Plugging {
                        client_id: cid,
                        cancelled,
                        ..
                    } if *cid == client_id => {
                        *cancelled = true;
                    }
                    _ => {}
                }
            }
            self.active_count
                .store(count_active_slots(&inner.slots), Ordering::SeqCst);
            out
        };
        let count = serials.len();
        for ser in serials {
            self.backend.unplug_x360(ser);
        }
        count
    }

    /// Unplugs every active virtual gamepad across all clients and cancels all in-flight
    /// `Plugging` reservations (used when `allow_gamepad` or `allow_input` is toggled off, or
    /// during host shutdown). Returns the number of active slots unplugged immediately.
    pub fn unplug_all(&self) -> usize {
        let serials: Vec<u32> = {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            let mut out = Vec::new();
            for slot in &mut inner.slots {
                match slot {
                    SlotEntry::Active(owner) => {
                        out.push(owner.serial_no);
                        *slot = SlotEntry::Vacant;
                    }
                    SlotEntry::Plugging { cancelled, .. } => {
                        *cancelled = true;
                    }
                    SlotEntry::Vacant => {}
                }
            }
            self.active_count.store(0, Ordering::SeqCst);
            out
        };
        let count = serials.len();
        for ser in serials {
            self.backend.unplug_x360(ser);
        }
        count
    }

    fn throttled_error(
        &self,
        client_id: u64,
        allowed: bool,
        slot: Option<u8>,
        code: GamepadErrorCode,
        message: String,
        now: Instant,
    ) -> Option<GamepadStatusPayload> {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let should_send = inner
            .last_error_by_client
            .get(&client_id)
            .is_none_or(|prev| now.saturating_duration_since(*prev) >= ERROR_STATUS_THROTTLE);
        if !should_send {
            return None;
        }
        inner.last_error_by_client.insert(client_id, now);
        let mask = compute_slots_mask(&inner.slots);
        let driver_state = if code == GamepadErrorCode::IoError && self.driver_available() {
            GamepadDriverState::Error
        } else {
            self.driver_state()
        };
        Some(
            GamepadStatusPayload {
                kind: GamepadStatusKind::Error,
                allowed,
                driver_state,
                slot,
                connected: false,
                active_slots_mask: mask,
                led_number: None,
                large_motor: 0,
                small_motor: 0,
                code: Some(code),
                message: Some(message),
            }
            .sanitized(),
        )
    }
}

fn compute_slots_mask(slots: &[SlotEntry; MAX_GAMEPAD_SLOTS as usize]) -> u8 {
    let mut mask = 0u8;
    for (idx, slot) in slots.iter().enumerate() {
        if matches!(slot, SlotEntry::Active(_)) {
            mask |= 1u8 << idx;
        }
    }
    mask
}

fn count_active_slots(slots: &[SlotEntry; MAX_GAMEPAD_SLOTS as usize]) -> u32 {
    slots
        .iter()
        .filter(|s| matches!(s, SlotEntry::Active(_)))
        .count() as u32
}

#[cfg(not(target_os = "windows"))]
struct NoopGamepadBackend;

#[cfg(not(target_os = "windows"))]
impl GamepadBackend for NoopGamepadBackend {
    fn probe_driver(&self) -> bool {
        false
    }

    fn plugin_x360(&self, _serial_no: u32, _on_rumble: RumbleCallback) -> Result<(), String> {
        Err("Virtual gamepad injection requires Windows with ViGEmBus.".into())
    }

    fn submit_x360_report(&self, _serial_no: u32, _report: XusbReport) -> Result<(), String> {
        Err("Virtual gamepad injection requires Windows with ViGEmBus.".into())
    }

    fn unplug_x360(&self, _serial_no: u32) {}
}

#[cfg(target_os = "windows")]
mod win_vigem {
    use super::{
        GamepadBackend, IOCTL_VIGEM_CHECK_VERSION, IOCTL_VIGEM_PLUGIN_TARGET,
        IOCTL_VIGEM_UNPLUG_TARGET, IOCTL_VIGEM_WAIT_DEVICE_READY, IOCTL_XUSB_REQUEST_NOTIFICATION,
        IOCTL_XUSB_SUBMIT_REPORT, RumbleCallback, VIGEM_COMMON_VERSION, VIGEM_TARGET_XBOX360_WIRED,
        VigemCheckVersion, VigemPluginTarget, VigemUnplugTarget, VigemWaitDeviceReady, XusbReport,
        XusbRequestNotification, XusbSubmitReport,
    };
    use std::collections::HashMap;
    use std::ffi::c_void;
    use std::sync::{Arc, Mutex};
    use std::thread::JoinHandle;
    use std::time::Duration;
    use windows::Win32::Devices::DeviceAndDriverInstallation::{
        DIGCF_DEVICEINTERFACE, DIGCF_PRESENT, HDEVINFO, SP_DEVICE_INTERFACE_DATA,
        SP_DEVICE_INTERFACE_DETAIL_DATA_W, SetupDiDestroyDeviceInfoList,
        SetupDiEnumDeviceInterfaces, SetupDiGetClassDevsW, SetupDiGetDeviceInterfaceDetailW,
    };
    use windows::Win32::Foundation::{
        CloseHandle, ERROR_INSUFFICIENT_BUFFER, ERROR_INVALID_FUNCTION, ERROR_IO_PENDING,
        ERROR_NO_MORE_ITEMS, ERROR_NOT_SUPPORTED, GENERIC_READ, GENERIC_WRITE, GetLastError,
        HANDLE, HWND, WAIT_OBJECT_0,
    };
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_FLAG_OVERLAPPED, FILE_SHARE_READ,
        FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows::Win32::System::IO::{CancelIoEx, DeviceIoControl, GetOverlappedResult, OVERLAPPED};
    use windows::Win32::System::Threading::{
        CreateEventW, INFINITE, ResetEvent, SetEvent, WaitForMultipleObjects, WaitForSingleObject,
    };
    use windows::core::{GUID, PCWSTR};

    /// `{96E42B22-F5E9-42F8-B043-ED0F932F014F}` (`GUID_DEVINTERFACE_BUSENUM_VIGEM`).
    const GUID_DEVINTERFACE_BUSENUM_VIGEM: GUID = GUID::from_values(
        0x96E4_2B22,
        0xF5E9,
        0x42F8,
        [0xB0, 0x43, 0xED, 0x0F, 0x93, 0x2F, 0x01, 0x4F],
    );

    const IOCTL_TIMEOUT_MS: u32 = 2_000;
    const READY_TIMEOUT_MS: u32 = 2_000;

    struct DevInfoGuard(HDEVINFO);

    impl Drop for DevInfoGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = SetupDiDestroyDeviceInfoList(self.0);
            }
        }
    }

    struct OwnedHandle(HANDLE);

    // SAFETY: Win32 overlapped device handles and manual-reset event handles are safe to share
    // across threads as long as concurrent `DeviceIoControl` calls use distinct `OVERLAPPED`
    // instances with distinct event handles and all pending I/O is cancelled & drained before drop.
    unsafe impl Send for OwnedHandle {}
    unsafe impl Sync for OwnedHandle {}

    impl Drop for OwnedHandle {
        fn drop(&mut self) {
            if !self.0.is_invalid() {
                unsafe {
                    let _ = CloseHandle(self.0);
                }
            }
        }
    }

    struct SlotHandle {
        stop_event: Arc<OwnedHandle>,
        notify_thread: Option<JoinHandle<()>>,
    }

    enum WinSlotState {
        Plugging,
        Active(SlotHandle),
    }

    struct BusState {
        bus_handle: Option<Arc<OwnedHandle>>,
        slots: HashMap<u32, WinSlotState>,
    }

    pub struct WinViGEmBackend {
        state: Mutex<BusState>,
    }

    impl WinViGEmBackend {
        pub fn new() -> Self {
            Self {
                state: Mutex::new(BusState {
                    bus_handle: None,
                    slots: HashMap::new(),
                }),
            }
        }

        fn ensure_bus_handle(state: &mut BusState) -> Result<Arc<OwnedHandle>, String> {
            if let Some(ref h) = state.bus_handle {
                return Ok(h.clone());
            }
            let h = Arc::new(open_verified_vigem_bus()?);
            state.bus_handle = Some(h.clone());
            Ok(h)
        }
    }

    impl GamepadBackend for WinViGEmBackend {
        fn probe_driver(&self) -> bool {
            let existing = self
                .state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .bus_handle
                .clone();
            if let Some(handle) = existing {
                let check = VigemCheckVersion {
                    size: std::mem::size_of::<VigemCheckVersion>() as u32,
                    version: VIGEM_COMMON_VERSION,
                };
                if ioctl_in_only(handle.0, IOCTL_VIGEM_CHECK_VERSION, &check, IOCTL_TIMEOUT_MS)
                    .is_ok()
                {
                    return true;
                }
                // Cached bus handle is no longer valid (driver reset/uninstalled): drop it when
                // no slots remain, then re-probe fresh.
                let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                if st.slots.is_empty()
                    && st
                        .bus_handle
                        .as_ref()
                        .is_some_and(|cur| Arc::ptr_eq(cur, &handle))
                {
                    st.bus_handle = None;
                }
            }
            open_verified_vigem_bus().is_ok()
        }

        fn plugin_x360(&self, serial_no: u32, on_rumble: RumbleCallback) -> Result<(), String> {
            let bus_handle = {
                let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                if st.slots.contains_key(&serial_no) {
                    return Err(format!(
                        "ViGEmBus slot {} is already occupied or plugging.",
                        serial_no.saturating_sub(1)
                    ));
                }
                let handle = Self::ensure_bus_handle(&mut st)?;
                st.slots.insert(serial_no, WinSlotState::Plugging);
                handle
            };

            let req = VigemPluginTarget {
                size: std::mem::size_of::<VigemPluginTarget>() as u32,
                serial_no,
                target_type: VIGEM_TARGET_XBOX360_WIRED,
                vendor_id: 0,
                product_id: 0,
            };
            if let Err(err) = ioctl_in_only(
                bus_handle.0,
                IOCTL_VIGEM_PLUGIN_TARGET,
                &req,
                IOCTL_TIMEOUT_MS,
            ) {
                self.remove_plugging_slot(serial_no);
                return Err(format!(
                    "ViGEmBus plugin failed (slot {}): {err}",
                    serial_no.saturating_sub(1)
                ));
            }

            let wait_req = VigemWaitDeviceReady {
                size: std::mem::size_of::<VigemWaitDeviceReady>() as u32,
                serial_no,
            };
            match ioctl_in_only_raw(
                bus_handle.0,
                IOCTL_VIGEM_WAIT_DEVICE_READY,
                &wait_req,
                READY_TIMEOUT_MS,
            ) {
                Ok(()) => {}
                Err(code)
                    if code == ERROR_INVALID_FUNCTION.0 || code == ERROR_NOT_SUPPORTED.0 =>
                {
                    std::thread::sleep(Duration::from_millis(50));
                }
                Err(code) => {
                    let unplug = VigemUnplugTarget {
                        size: std::mem::size_of::<VigemUnplugTarget>() as u32,
                        serial_no,
                    };
                    let _ = ioctl_in_only(
                        bus_handle.0,
                        IOCTL_VIGEM_UNPLUG_TARGET,
                        &unplug,
                        IOCTL_TIMEOUT_MS,
                    );
                    self.remove_plugging_slot(serial_no);
                    return Err(format!(
                        "ViGEmBus device did not become ready (win32 error 0x{code:08x})."
                    ));
                }
            }

            let stop_event = match create_manual_reset_event() {
                Ok(ev) => Arc::new(ev),
                Err(err) => {
                    let unplug = VigemUnplugTarget {
                        size: std::mem::size_of::<VigemUnplugTarget>() as u32,
                        serial_no,
                    };
                    let _ = ioctl_in_only(
                        bus_handle.0,
                        IOCTL_VIGEM_UNPLUG_TARGET,
                        &unplug,
                        IOCTL_TIMEOUT_MS,
                    );
                    self.remove_plugging_slot(serial_no);
                    return Err(err);
                }
            };
            let stop_for_thread = stop_event.clone();
            let handle_for_thread = bus_handle.clone();
            let notify_thread = std::thread::Builder::new()
                .name(format!("versyxdesk-vigem-{serial_no}"))
                .spawn(move || {
                    run_xusb_notification_loop(
                        handle_for_thread,
                        stop_for_thread,
                        serial_no,
                        on_rumble,
                    );
                })
                .ok();

            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.slots.insert(
                serial_no,
                WinSlotState::Active(SlotHandle {
                    stop_event,
                    notify_thread,
                }),
            );
            Ok(())
        }

        fn submit_x360_report(&self, serial_no: u32, report: XusbReport) -> Result<(), String> {
            let bus_handle = {
                let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                if !matches!(st.slots.get(&serial_no), Some(WinSlotState::Active(_))) {
                    return Err("Virtual gamepad slot is not connected.".into());
                }
                st.bus_handle
                    .clone()
                    .ok_or_else(|| "ViGEmBus handle is not open.".to_string())?
            };
            let req = XusbSubmitReport {
                size: std::mem::size_of::<XusbSubmitReport>() as u32,
                serial_no,
                report,
            };
            ioctl_in_only(
                bus_handle.0,
                IOCTL_XUSB_SUBMIT_REPORT,
                &req,
                IOCTL_TIMEOUT_MS,
            )
            .map_err(|e| format!("ViGEmBus submit report failed: {e}"))
        }

        fn unplug_x360(&self, serial_no: u32) {
            let (bus_handle, slot_handle) = {
                let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                let slot = match st.slots.remove(&serial_no) {
                    Some(WinSlotState::Active(h)) => Some(h),
                    _ => None,
                };
                let handle = st.bus_handle.clone();
                (handle, slot)
            };

            if let Some(ref handle) = bus_handle {
                let neutral = XusbSubmitReport {
                    size: std::mem::size_of::<XusbSubmitReport>() as u32,
                    serial_no,
                    report: XusbReport::default(),
                };
                let _ = ioctl_in_only(handle.0, IOCTL_XUSB_SUBMIT_REPORT, &neutral, 500);
            }

            if let Some(mut slot) = slot_handle {
                unsafe {
                    let _ = SetEvent(slot.stop_event.0);
                }
                if let Some(join) = slot.notify_thread.take() {
                    let _ = join.join();
                }
            }

            if let Some(ref handle) = bus_handle {
                let unplug = VigemUnplugTarget {
                    size: std::mem::size_of::<VigemUnplugTarget>() as u32,
                    serial_no,
                };
                let _ = ioctl_in_only(
                    handle.0,
                    IOCTL_VIGEM_UNPLUG_TARGET,
                    &unplug,
                    IOCTL_TIMEOUT_MS,
                );
            }

            self.drop_bus_if_empty();
        }
    }

    impl WinViGEmBackend {
        fn remove_plugging_slot(&self, serial_no: u32) {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if matches!(st.slots.get(&serial_no), Some(WinSlotState::Plugging)) {
                st.slots.remove(&serial_no);
            }
            if st.slots.is_empty() {
                st.bus_handle = None;
            }
        }

        fn drop_bus_if_empty(&self) {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if st.slots.is_empty() {
                st.bus_handle = None;
            }
        }
    }

    fn create_manual_reset_event() -> Result<OwnedHandle, String> {
        unsafe { CreateEventW(None, true, false, PCWSTR::null()) }
            .map(OwnedHandle)
            .map_err(|e| format!("CreateEventW failed: {e}"))
    }

    fn open_verified_vigem_bus() -> Result<OwnedHandle, String> {
        const _: () = assert!(
            std::mem::align_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>()
                <= std::mem::align_of::<u32>()
        );

        let dev_info = unsafe {
            SetupDiGetClassDevsW(
                Some(&GUID_DEVINTERFACE_BUSENUM_VIGEM),
                PCWSTR::null(),
                Some(HWND::default()),
                DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
            )
        }
        .map_err(|e| format!("ViGEmBus enumeration failed: {e}"))?;
        let _dev_guard = DevInfoGuard(dev_info);

        let mut index = 0u32;
        loop {
            let mut iface_data = SP_DEVICE_INTERFACE_DATA {
                cbSize: std::mem::size_of::<SP_DEVICE_INTERFACE_DATA>() as u32,
                ..Default::default()
            };
            if let Err(err) = unsafe {
                SetupDiEnumDeviceInterfaces(
                    dev_info,
                    None,
                    &GUID_DEVINTERFACE_BUSENUM_VIGEM,
                    index,
                    &mut iface_data,
                )
            } {
                if unsafe { GetLastError() } == ERROR_NO_MORE_ITEMS {
                    return Err(
                        "ViGEmBus virtual controller driver is not installed on this host.".into(),
                    );
                }
                return Err(format!("ViGEmBus interface enumeration failed: {err}"));
            }
            index = index.saturating_add(1);

            let mut required_bytes = 0u32;
            let _ = unsafe {
                SetupDiGetDeviceInterfaceDetailW(
                    dev_info,
                    &iface_data,
                    None,
                    0,
                    Some(&mut required_bytes),
                    None,
                )
            };
            let last_err = unsafe { GetLastError() };
            if last_err != ERROR_INSUFFICIENT_BUFFER
                || required_bytes < std::mem::size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32
                || required_bytes > 65_536
            {
                continue;
            }

            // Allocate a `u32`-aligned backing buffer so `SP_DEVICE_INTERFACE_DETAIL_DATA_W`
            // (which has `align_of == 4` on x86_64/aarch64) is always properly aligned.
            let mut buf =
                vec![0u32; (required_bytes as usize).div_ceil(std::mem::size_of::<u32>())];
            let detail_ptr = buf
                .as_mut_ptr()
                .cast::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>();
            unsafe {
                (*detail_ptr).cbSize =
                    std::mem::size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
            }
            if unsafe {
                SetupDiGetDeviceInterfaceDetailW(
                    dev_info,
                    &iface_data,
                    Some(detail_ptr),
                    required_bytes,
                    None,
                    None,
                )
            }
            .is_err()
            {
                continue;
            }

            let path_ptr = unsafe { std::ptr::addr_of!((*detail_ptr).DevicePath) }.cast::<u16>();
            let handle = match unsafe {
                CreateFileW(
                    PCWSTR(path_ptr),
                    GENERIC_READ.0 | GENERIC_WRITE.0,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    None,
                    OPEN_EXISTING,
                    FILE_ATTRIBUTE_NORMAL | FILE_FLAG_OVERLAPPED,
                    None,
                )
            } {
                Ok(h) if !h.is_invalid() => OwnedHandle(h),
                _ => continue,
            };

            let check = VigemCheckVersion {
                size: std::mem::size_of::<VigemCheckVersion>() as u32,
                version: VIGEM_COMMON_VERSION,
            };
            if ioctl_in_only(handle.0, IOCTL_VIGEM_CHECK_VERSION, &check, IOCTL_TIMEOUT_MS).is_ok()
            {
                return Ok(handle);
            }
        }
    }

    fn ioctl_in_only<T>(
        handle: HANDLE,
        ioctl: u32,
        input: &T,
        timeout_ms: u32,
    ) -> Result<(), String> {
        ioctl_in_only_raw(handle, ioctl, input, timeout_ms)
            .map_err(|code| format!("win32 error 0x{code:08x}"))
    }

    fn ioctl_in_only_raw<T>(
        handle: HANDLE,
        ioctl: u32,
        input: &T,
        timeout_ms: u32,
    ) -> Result<(), u32> {
        let ev = create_manual_reset_event().map_err(|_| 0xFFFF_FFFFu32)?;
        let mut ov = OVERLAPPED {
            hEvent: ev.0,
            ..Default::default()
        };
        let mut returned = 0u32;
        let res = unsafe {
            DeviceIoControl(
                handle,
                ioctl,
                Some((input as *const T).cast::<c_void>()),
                std::mem::size_of::<T>() as u32,
                None,
                0,
                Some(&mut returned),
                Some(&mut ov),
            )
        };
        if res.is_ok() {
            return Ok(());
        }
        let err = unsafe { GetLastError() };
        if err != ERROR_IO_PENDING {
            return Err(err.0);
        }
        let wait = unsafe { WaitForSingleObject(ev.0, timeout_ms) };
        if wait != WAIT_OBJECT_0 {
            unsafe {
                let _ = CancelIoEx(handle, Some(&ov));
                let _ = GetOverlappedResult(handle, &ov, &mut returned, true);
            }
            return Err(wait.0);
        }
        unsafe { GetOverlappedResult(handle, &ov, &mut returned, false) }
            .map_err(|_| unsafe { GetLastError().0 })
    }

    fn run_xusb_notification_loop(
        bus_handle: Arc<OwnedHandle>,
        stop_event: Arc<OwnedHandle>,
        serial_no: u32,
        on_rumble: RumbleCallback,
    ) {
        let Ok(io_event) = create_manual_reset_event() else {
            return;
        };
        let handles = [io_event.0, stop_event.0];

        loop {
            // Always poll `stop_event` non-blockingly so even synchronous IOCTL completions exit
            // promptly when `unplug_x360` signals stop and joins this thread.
            if unsafe { WaitForSingleObject(stop_event.0, 0) } == WAIT_OBJECT_0 {
                break;
            }
            unsafe {
                let _ = ResetEvent(io_event.0);
            }
            let mut notif = XusbRequestNotification {
                size: std::mem::size_of::<XusbRequestNotification>() as u32,
                serial_no,
                large_motor: 0,
                small_motor: 0,
                led_number: 0,
            };
            let mut ov = OVERLAPPED {
                hEvent: io_event.0,
                ..Default::default()
            };
            let mut returned = 0u32;
            let req_size = std::mem::size_of::<XusbRequestNotification>() as u32;
            let ok = unsafe {
                DeviceIoControl(
                    bus_handle.0,
                    IOCTL_XUSB_REQUEST_NOTIFICATION,
                    Some((&notif as *const XusbRequestNotification).cast::<c_void>()),
                    req_size,
                    Some((&mut notif as *mut XusbRequestNotification).cast::<c_void>()),
                    req_size,
                    Some(&mut returned),
                    Some(&mut ov),
                )
            };
            if ok.is_err() {
                let err = unsafe { GetLastError() };
                if err != ERROR_IO_PENDING {
                    break;
                }
                let wait = unsafe { WaitForMultipleObjects(&handles, false, INFINITE) };
                if wait != WAIT_OBJECT_0 {
                    unsafe {
                        let _ = CancelIoEx(bus_handle.0, Some(&ov));
                        let _ = GetOverlappedResult(bus_handle.0, &ov, &mut returned, true);
                    }
                    break;
                }
                if unsafe { GetOverlappedResult(bus_handle.0, &ov, &mut returned, false) }.is_err()
                {
                    break;
                }
            } else if unsafe { WaitForSingleObject(stop_event.0, 0) } == WAIT_OBJECT_0 {
                break;
            }

            on_rumble(notif.large_motor, notif.small_motor, notif.led_number);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Condvar;
    use std::sync::atomic::AtomicBool;

    struct MockBackend {
        driver_present: AtomicBool,
        plugged: Mutex<Vec<u32>>,
        unplugged: Mutex<Vec<u32>>,
        reports: Mutex<Vec<(u32, XusbReport)>>,
        rumble_cbs: Mutex<HashMap<u32, RumbleCallback>>,
    }

    impl MockBackend {
        fn new(driver_present: bool) -> Arc<Self> {
            Arc::new(Self {
                driver_present: AtomicBool::new(driver_present),
                plugged: Mutex::new(Vec::new()),
                unplugged: Mutex::new(Vec::new()),
                reports: Mutex::new(Vec::new()),
                rumble_cbs: Mutex::new(HashMap::new()),
            })
        }

        fn trigger_rumble(&self, serial_no: u32, large: u8, small: u8, led: u8) {
            if let Some(cb) = self.rumble_cbs.lock().unwrap().get(&serial_no).cloned() {
                cb(large, small, led);
            }
        }
    }

    impl GamepadBackend for MockBackend {
        fn probe_driver(&self) -> bool {
            self.driver_present.load(Ordering::Acquire)
        }

        fn plugin_x360(&self, serial_no: u32, on_rumble: RumbleCallback) -> Result<(), String> {
            if !self.probe_driver() {
                return Err("ViGEmBus missing".into());
            }
            self.plugged.lock().unwrap().push(serial_no);
            self.rumble_cbs.lock().unwrap().insert(serial_no, on_rumble);
            Ok(())
        }

        fn submit_x360_report(&self, serial_no: u32, report: XusbReport) -> Result<(), String> {
            self.reports.lock().unwrap().push((serial_no, report));
            Ok(())
        }

        fn unplug_x360(&self, serial_no: u32) {
            self.reports
                .lock()
                .unwrap()
                .push((serial_no, XusbReport::default()));
            self.rumble_cbs.lock().unwrap().remove(&serial_no);
            self.unplugged.lock().unwrap().push(serial_no);
        }
    }

    struct BlockingMockBackend {
        entered_plug: (Mutex<bool>, Condvar),
        release_plug: (Mutex<bool>, Condvar),
        plugged: Mutex<Vec<u32>>,
        unplugged: Mutex<Vec<u32>>,
    }

    impl BlockingMockBackend {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                entered_plug: (Mutex::new(false), Condvar::new()),
                release_plug: (Mutex::new(false), Condvar::new()),
                plugged: Mutex::new(Vec::new()),
                unplugged: Mutex::new(Vec::new()),
            })
        }

        fn wait_until_plug_entered(&self) {
            let (lock, cv) = &self.entered_plug;
            let mut entered = lock.lock().unwrap();
            while !*entered {
                entered = cv.wait(entered).unwrap();
            }
        }

        fn allow_plug_to_finish(&self) {
            let (lock, cv) = &self.release_plug;
            *lock.lock().unwrap() = true;
            cv.notify_all();
        }
    }

    impl GamepadBackend for BlockingMockBackend {
        fn probe_driver(&self) -> bool {
            true
        }

        fn plugin_x360(&self, serial_no: u32, _on_rumble: RumbleCallback) -> Result<(), String> {
            self.plugged.lock().unwrap().push(serial_no);
            {
                let (lock, cv) = &self.entered_plug;
                *lock.lock().unwrap() = true;
                cv.notify_all();
            }
            {
                let (lock, cv) = &self.release_plug;
                let mut rel = lock.lock().unwrap();
                while !*rel {
                    rel = cv.wait(rel).unwrap();
                }
            }
            Ok(())
        }

        fn submit_x360_report(&self, _serial_no: u32, _report: XusbReport) -> Result<(), String> {
            Ok(())
        }

        fn unplug_x360(&self, serial_no: u32) {
            self.unplugged.lock().unwrap().push(serial_no);
        }
    }

    #[test]
    fn vigem_ioctl_codes_and_repr_c_struct_sizes_match_bus_shared_abi() {
        assert_eq!(IOCTL_VIGEM_PLUGIN_TARGET, 0x002A_A004);
        assert_eq!(IOCTL_VIGEM_UNPLUG_TARGET, 0x002A_A008);
        assert_eq!(IOCTL_VIGEM_CHECK_VERSION, 0x002A_A00C);
        assert_eq!(IOCTL_VIGEM_WAIT_DEVICE_READY, 0x002A_A010);
        assert_eq!(IOCTL_XUSB_REQUEST_NOTIFICATION, 0x002A_E804);
        assert_eq!(IOCTL_XUSB_SUBMIT_REPORT, 0x002A_A808);

        assert_eq!(std::mem::size_of::<VigemCheckVersion>(), 8);
        assert_eq!(std::mem::size_of::<VigemPluginTarget>(), 16);
        assert_eq!(std::mem::size_of::<VigemUnplugTarget>(), 8);
        assert_eq!(std::mem::size_of::<VigemWaitDeviceReady>(), 8);
        assert_eq!(std::mem::size_of::<XusbReport>(), 12);
        assert_eq!(std::mem::size_of::<XusbSubmitReport>(), 20);
        assert_eq!(std::mem::size_of::<XusbRequestNotification>(), 12);
    }

    #[test]
    fn policy_disabled_and_driver_missing_fail_closed_with_error_throttling() {
        let t0 = Instant::now();
        let backend = MockBackend::new(false);
        let mgr = GamepadManager::with_backend(backend.clone());
        assert!(!mgr.driver_available());
        assert_eq!(mgr.active_count(), 0);

        let alive = AtomicBool::new(true);
        let gp_off = AtomicBool::new(false);
        let gp_on = AtomicBool::new(true);
        let in_on = AtomicBool::new(true);

        let ev = GamepadEventPayload {
            slot: 0,
            connected: true,
            ..Default::default()
        };
        let err1 = mgr
            .handle_event(1, &alive, &gp_off, &in_on, ev, t0)
            .expect("first error emitted");
        assert!(!err1.allowed);
        assert_eq!(err1.kind, GamepadStatusKind::Error);
        assert_eq!(err1.code, Some(GamepadErrorCode::PolicyDisabled));
        assert!(
            mgr.handle_event(
                1,
                &alive,
                &gp_off,
                &in_on,
                ev,
                t0 + Duration::from_millis(500)
            )
            .is_none(),
            "second error within 2s must be throttled"
        );
        assert!(
            mgr.handle_event(1, &alive, &gp_off, &in_on, ev, t0 + Duration::from_secs(3))
                .is_some(),
            "error after 2s cooldown must be emitted"
        );

        let miss = mgr
            .handle_event(2, &alive, &gp_on, &in_on, ev, t0)
            .expect("driver missing error");
        assert!(miss.allowed);
        assert_eq!(miss.driver_state, GamepadDriverState::NotInstalled);
        assert_eq!(miss.code, Some(GamepadErrorCode::DriverMissing));
        assert_eq!(mgr.active_count(), 0);
    }

    #[test]
    fn plug_report_slot_busy_and_unplug_cleanup_enforce_ownership() {
        let t0 = Instant::now();
        let backend = MockBackend::new(true);
        let mgr = GamepadManager::with_backend(backend.clone());
        let alive = AtomicBool::new(true);
        let gp_on = AtomicBool::new(true);
        let in_on = AtomicBool::new(true);

        let st = mgr
            .handle_event(
                10,
                &alive,
                &gp_on,
                &in_on,
                GamepadEventPayload {
                    slot: 0,
                    connected: true,
                    ..Default::default()
                },
                t0,
            )
            .expect("connect status");
        assert_eq!(st.kind, GamepadStatusKind::SlotState);
        assert!(st.connected);
        assert!(st.code.is_none());
        assert_eq!(st.active_slots_mask, 0b0001);
        assert_eq!(mgr.active_count(), 1);

        let rep_res = mgr.handle_event(
            10,
            &alive,
            &gp_on,
            &in_on,
            GamepadEventPayload {
                slot: 0,
                connected: true,
                buttons: 0xFFFF,
                left_trigger: 200,
                right_trigger: 50,
                thumb_lx: -12345,
                thumb_ly: 32767,
                thumb_rx: 0,
                thumb_ry: -32768,
                seq: 1,
            },
            t0 + Duration::from_millis(10),
        );
        assert!(rep_res.is_none());
        {
            let reports = backend.reports.lock().unwrap();
            assert_eq!(reports.len(), 2);
            assert_eq!(reports[1].0, 1);
            assert_eq!(reports[1].1.w_buttons, GAMEPAD_BUTTONS_VALID_MASK);
            assert_eq!(reports[1].1.b_left_trigger, 200);
            assert_eq!(reports[1].1.s_thumb_lx, -12345);
        }

        let busy = mgr
            .handle_event(
                20,
                &alive,
                &gp_on,
                &in_on,
                GamepadEventPayload {
                    slot: 0,
                    connected: true,
                    ..Default::default()
                },
                t0 + Duration::from_millis(20),
            )
            .expect("slot_busy error");
        assert_eq!(busy.code, Some(GamepadErrorCode::SlotBusy));
        assert!(
            mgr.handle_event(
                20,
                &alive,
                &gp_on,
                &in_on,
                GamepadEventPayload {
                    slot: 0,
                    connected: false,
                    ..Default::default()
                },
                t0 + Duration::from_millis(30),
            )
            .is_none()
        );
        assert_eq!(mgr.active_count(), 1);

        let st2 = mgr
            .handle_event(
                20,
                &alive,
                &gp_on,
                &in_on,
                GamepadEventPayload {
                    slot: 1,
                    connected: true,
                    ..Default::default()
                },
                t0 + Duration::from_millis(40),
            )
            .expect("slot 1 connect");
        assert_eq!(st2.active_slots_mask, 0b0011);
        assert_eq!(mgr.active_count(), 2);

        assert_eq!(mgr.unplug_client(10), 1);
        assert_eq!(mgr.active_slots_mask(), 0b0010);
        assert_eq!(backend.unplugged.lock().unwrap().as_slice(), &[1]);
        assert_eq!(
            backend.reports.lock().unwrap().last().unwrap(),
            &(1, XusbReport::default())
        );

        assert_eq!(mgr.unplug_all(), 1);
        assert_eq!(mgr.active_slots_mask(), 0);
        assert_eq!(mgr.active_count(), 0);
        assert_eq!(backend.unplugged.lock().unwrap().as_slice(), &[1, 2]);
    }

    #[test]
    fn concurrent_plug_rejects_second_client_and_inflight_cancel_prevents_zombie_slot() {
        let t0 = Instant::now();
        let backend = BlockingMockBackend::new();
        let mgr = GamepadManager::with_backend(backend.clone());
        let alive1 = Arc::new(AtomicBool::new(true));
        let alive2 = Arc::new(AtomicBool::new(true));
        let gp_on = Arc::new(AtomicBool::new(true));
        let in_on = Arc::new(AtomicBool::new(true));

        let mgr_t1 = mgr.clone();
        let a1 = alive1.clone();
        let g1 = gp_on.clone();
        let i1 = in_on.clone();
        let t1 = std::thread::spawn(move || {
            mgr_t1.handle_event(
                1,
                &a1,
                &g1,
                &i1,
                GamepadEventPayload {
                    slot: 0,
                    connected: true,
                    ..Default::default()
                },
                t0,
            )
        });

        backend.wait_until_plug_entered();

        let busy = mgr
            .handle_event(
                2,
                &alive2,
                &gp_on,
                &in_on,
                GamepadEventPayload {
                    slot: 0,
                    connected: true,
                    ..Default::default()
                },
                t0 + Duration::from_millis(5),
            )
            .expect("second client must get SlotBusy during Plugging");
        assert_eq!(busy.code, Some(GamepadErrorCode::SlotBusy));
        assert_eq!(backend.plugged.lock().unwrap().as_slice(), &[1]);
        assert!(backend.unplugged.lock().unwrap().is_empty());

        // Client 1 disconnects while `plugin_x360` is still in flight.
        alive1.store(false, Ordering::SeqCst);
        assert_eq!(mgr.unplug_client(1), 0);

        backend.allow_plug_to_finish();
        let t1_res = t1.join().unwrap();
        assert!(
            t1_res.is_none(),
            "cancelled in-flight plug must not emit connected status"
        );
        assert_eq!(mgr.active_count(), 0);
        assert_eq!(mgr.active_slots_mask(), 0);
        assert_eq!(backend.unplugged.lock().unwrap().as_slice(), &[1]);

        // Stale post-disconnect and post-disable events must NEVER plug a controller.
        let post_dc = mgr.handle_event(
            1,
            &alive1,
            &gp_on,
            &in_on,
            GamepadEventPayload {
                slot: 0,
                connected: true,
                ..Default::default()
            },
            t0 + Duration::from_millis(20),
        );
        assert!(post_dc.is_none());
        assert_eq!(mgr.active_count(), 0);

        gp_on.store(false, Ordering::SeqCst);
        let post_disable = mgr
            .handle_event(
                2,
                &alive2,
                &gp_on,
                &in_on,
                GamepadEventPayload {
                    slot: 0,
                    connected: true,
                    ..Default::default()
                },
                t0 + Duration::from_secs(3),
            )
            .expect("policy disabled status");
        assert_eq!(post_disable.code, Some(GamepadErrorCode::PolicyDisabled));
        assert_eq!(mgr.active_count(), 0);
        assert_eq!(backend.plugged.lock().unwrap().as_slice(), &[1]);
    }

    #[test]
    fn rumble_notifications_coalesce_at_30hz_and_never_drop_motor_stop() {
        let t0 = Instant::now();
        let backend = MockBackend::new(true);
        let mgr = GamepadManager::with_backend(backend.clone());
        let alive = AtomicBool::new(true);
        let gp_on = AtomicBool::new(true);
        let in_on = AtomicBool::new(true);
        let received: Arc<Mutex<Vec<(u64, GamepadStatusPayload)>>> =
            Arc::new(Mutex::new(Vec::new()));
        let rec_clone = received.clone();
        mgr.set_rumble_sink(Arc::new(move |cid, payload| {
            rec_clone.lock().unwrap().push((cid, payload));
        }));

        let _ = mgr.handle_event(
            7,
            &alive,
            &gp_on,
            &in_on,
            GamepadEventPayload {
                slot: 0,
                connected: true,
                ..Default::default()
            },
            t0,
        );

        mgr.on_backend_rumble(7, 0, 200, 100, 0, t0);
        mgr.on_backend_rumble(7, 0, 210, 120, 0, t0 + Duration::from_millis(10));
        mgr.on_backend_rumble(7, 0, 0, 0, 0, t0 + Duration::from_millis(15));
        mgr.on_backend_rumble(7, 0, 0, 0, 0, t0 + Duration::from_millis(100));
        mgr.on_backend_rumble(7, 0, 150, 80, 0, t0 + Duration::from_millis(120));
        backend.trigger_rumble(1, 0, 0, 0);

        let events = received.lock().unwrap();
        assert_eq!(events.len(), 4);
        assert_eq!(events[0].0, 7);
        assert_eq!(events[0].1.kind, GamepadStatusKind::Rumble);
        assert_eq!((events[0].1.large_motor, events[0].1.small_motor), (200, 100));
        assert_eq!(events[0].1.led_number, Some(0));
        assert_eq!((events[1].1.large_motor, events[1].1.small_motor), (0, 0));
        assert_eq!((events[2].1.large_motor, events[2].1.small_motor), (150, 80));
        assert_eq!((events[3].1.large_motor, events[3].1.small_motor), (0, 0));
    }
}
