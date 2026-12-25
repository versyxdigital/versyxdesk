//! Lock-free Win32 Raw Input (`WM_INPUT`) + `ClipCursor` manager for Relative Mouse Lock Mode.
//!
//! Design invariants:
//! - Zero Mutex acquisition and zero GPUI `RefCell` borrows inside the ComCtl32 `WM_INPUT`
//!   window subclass: raw mouse deltas, 5-button edges (L/M/R/X1/X2), and wheel counts are
//!   scaled using per-HWND atomics and pushed onto an unbounded MPSC channel drained directly
//!   into `DesktopSession::send_human_relative_mouse(...)` on a Tokio task (sub-millisecond
//!   latency bypassing GPUI's frame loop).
//! - Unbreakable auto-release: `WM_KILLFOCUS`, `WM_CANCELMODE`, `WM_ACTIVATE(WA_INACTIVE)`,
//!   `WM_ENTERSIZEMOVE`, and `WM_NCDESTROY` immediately call `ClipCursor(None)`, unregister
//!   `RIDEV_REMOVE`, restore the OS cursor, emit a zero-button release packet if any button was
//!   held, and notify GPUI asynchronously so the user's cursor can never be trapped.
//! - Single-window ownership: at most one VersyxDesk window holds Raw Input + `ClipCursor` at
//!   any time; locking a second window (e.g., pop-out display) cleanly releases the prior window
//!   first so process-wide `RegisterRawInputDevices` never conflicts.
//! - Zero overhead when unlocked: Raw Input is registered ONLY while locked and unregistered
//!   immediately upon release.

use gpui::{Bounds, Pixels};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU8, AtomicU16, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;
use versyxdesk_core::desktop::native_proto::{
    RELATIVE_MOUSE_BUTTON_MASK, RELATIVE_MOUSE_DELTA_MAX,
};
use versyxdesk_core::desktop::session_manager::DesktopSession;
use versyxdesk_core::types::{
    RELATIVE_MOUSE_SENSITIVITY_MAX_PCT, RELATIVE_MOUSE_SENSITIVITY_MIN_PCT,
};
#[cfg(test)]
use versyxdesk_core::types::RELATIVE_MOUSE_SENSITIVITY_DEFAULT_PCT;

/// Portable Win32 `RAWMOUSE::usFlags` bit indicating absolute coordinates (touch/pen emulation).
pub const RAW_MOUSE_MOVE_ABSOLUTE: u16 = 0x0001;

// Portable Win32 `RI_MOUSE_*` button/wheel flag constants (kept platform-independent for unit tests).
pub const RI_FLAG_LEFT_DOWN: u16 = 0x0001;
pub const RI_FLAG_LEFT_UP: u16 = 0x0002;
pub const RI_FLAG_RIGHT_DOWN: u16 = 0x0004;
pub const RI_FLAG_RIGHT_UP: u16 = 0x0008;
pub const RI_FLAG_MIDDLE_DOWN: u16 = 0x0010;
pub const RI_FLAG_MIDDLE_UP: u16 = 0x0020;
pub const RI_FLAG_BUTTON_4_DOWN: u16 = 0x0040;
pub const RI_FLAG_BUTTON_4_UP: u16 = 0x0080;
pub const RI_FLAG_BUTTON_5_DOWN: u16 = 0x0100;
pub const RI_FLAG_BUTTON_5_UP: u16 = 0x0200;
pub const RI_FLAG_WHEEL: u16 = 0x0400;
pub const RI_FLAG_HWHEEL: u16 = 0x0800;

/// Preset sensitivity percentages exposed in the UI (`0.5×`, `1.0×`, `1.5×`, `2.0×`).
pub const RELATIVE_MOUSE_SENSITIVITY_PRESETS: [(u16, &str); 4] = [
    (50, "0.5×"),
    (100, "1.0×"),
    (150, "1.5×"),
    (200, "2.0×"),
];

/// Single relative mouse packet produced from a `WM_INPUT` raw mouse sample.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RelativeMouseSample {
    pub dx: i32,
    pub dy: i32,
    pub button_mask: u8,
    pub wheel_delta_y: i16,
    pub wheel_delta_x: i16,
}

/// Pure-Rust drift-free sensitivity scaler and `RI_MOUSE_*` 5-button state tracker.
///
/// Accumulates fractional sub-count remainders across packets so non-integer sensitivities
/// (such as `0.5×` or `1.5×`) never lose micro-movements or drift asymmetrically.
#[cfg(test)]
#[derive(Debug, Clone)]
pub struct RelativeMouseScaler {
    sensitivity_pct: u16,
    rem_x: f32,
    rem_y: f32,
    button_mask: u8,
}

#[cfg(test)]
impl Default for RelativeMouseScaler {
    fn default() -> Self {
        Self::new(RELATIVE_MOUSE_SENSITIVITY_DEFAULT_PCT)
    }
}

#[cfg(test)]
impl RelativeMouseScaler {
    pub fn new(sensitivity_pct: u16) -> Self {
        Self {
            sensitivity_pct: sensitivity_pct.clamp(
                RELATIVE_MOUSE_SENSITIVITY_MIN_PCT,
                RELATIVE_MOUSE_SENSITIVITY_MAX_PCT,
            ),
            rem_x: 0.0,
            rem_y: 0.0,
            button_mask: 0,
        }
    }

    pub fn sensitivity_pct(&self) -> u16 {
        self.sensitivity_pct
    }

    pub fn button_mask(&self) -> u8 {
        self.button_mask
    }

    /// Scales raw HID counts `(raw_dx, raw_dy)` by `sensitivity_pct / 100.0` with fractional
    /// remainder preservation. At exact `100%`, bypasses floating point for bit-exact 1:1 counts.
    pub fn scale_delta(&mut self, raw_dx: i32, raw_dy: i32) -> (i32, i32) {
        if self.sensitivity_pct == 100 {
            self.rem_x = 0.0;
            self.rem_y = 0.0;
            return (
                raw_dx.clamp(-RELATIVE_MOUSE_DELTA_MAX, RELATIVE_MOUSE_DELTA_MAX),
                raw_dy.clamp(-RELATIVE_MOUSE_DELTA_MAX, RELATIVE_MOUSE_DELTA_MAX),
            );
        }
        let (dx, nx) = scale_axis_with_remainder(raw_dx, self.sensitivity_pct, self.rem_x);
        let (dy, ny) = scale_axis_with_remainder(raw_dy, self.sensitivity_pct, self.rem_y);
        self.rem_x = nx;
        self.rem_y = ny;
        (dx, dy)
    }

    /// Processes a single Win32 `RAWMOUSE` event.
    ///
    /// Returns `None` for absolute pointer emulation packets (`MOUSE_MOVE_ABSOLUTE`) or sub-count
    /// moves that produced no integer delta, button change, or wheel delta yet.
    pub fn process_raw_mouse(
        &mut self,
        us_flags: u16,
        last_x: i32,
        last_y: i32,
        us_button_flags: u16,
        us_button_data: u16,
    ) -> Option<RelativeMouseSample> {
        if (us_flags & RAW_MOUSE_MOVE_ABSOLUTE) != 0 {
            return None;
        }
        let (dx, dy) = self.scale_delta(last_x, last_y);
        let prev_mask = self.button_mask;
        let (next_mask, wheel_delta_y, wheel_delta_x) =
            apply_raw_mouse_button_flags(prev_mask, us_button_flags, us_button_data);
        self.button_mask = next_mask;
        if dx == 0 && dy == 0 && next_mask == prev_mask && wheel_delta_y == 0 && wheel_delta_x == 0
        {
            return None;
        }
        Some(RelativeMouseSample {
            dx,
            dy,
            button_mask: next_mask,
            wheel_delta_y,
            wheel_delta_x,
        })
    }
}

/// Scales one axis count with drift-free fractional remainder accumulation.
#[inline]
pub fn scale_axis_with_remainder(raw: i32, sensitivity_pct: u16, prev_rem: f32) -> (i32, f32) {
    let pct = sensitivity_pct.clamp(
        RELATIVE_MOUSE_SENSITIVITY_MIN_PCT,
        RELATIVE_MOUSE_SENSITIVITY_MAX_PCT,
    );
    if pct == 100 {
        return (
            raw.clamp(-RELATIVE_MOUSE_DELTA_MAX, RELATIVE_MOUSE_DELTA_MAX),
            0.0,
        );
    }
    let factor = f32::from(pct) / 100.0;
    let total = (raw as f32) * factor + if prev_rem.is_finite() { prev_rem } else { 0.0 };
    let trunc = total.trunc();
    let rem = total - trunc;
    let out = (trunc as i32).clamp(-RELATIVE_MOUSE_DELTA_MAX, RELATIVE_MOUSE_DELTA_MAX);
    (out, if rem.is_finite() { rem } else { 0.0 })
}

/// Applies Win32 `RI_MOUSE_*` button transitions and wheel data onto a 5-button Versyx wire mask
/// (`0x01=Left`, `0x02=Middle`, `0x04=Right`, `0x08=X1`, `0x10=X2`).
#[inline]
pub fn apply_raw_mouse_button_flags(
    prev_mask: u8,
    us_button_flags: u16,
    us_button_data: u16,
) -> (u8, i16, i16) {
    let mut mask = prev_mask & RELATIVE_MOUSE_BUTTON_MASK;
    if (us_button_flags & RI_FLAG_LEFT_DOWN) != 0 {
        mask |= 0x01;
    }
    if (us_button_flags & RI_FLAG_LEFT_UP) != 0 {
        mask &= !0x01;
    }
    if (us_button_flags & RI_FLAG_MIDDLE_DOWN) != 0 {
        mask |= 0x02;
    }
    if (us_button_flags & RI_FLAG_MIDDLE_UP) != 0 {
        mask &= !0x02;
    }
    if (us_button_flags & RI_FLAG_RIGHT_DOWN) != 0 {
        mask |= 0x04;
    }
    if (us_button_flags & RI_FLAG_RIGHT_UP) != 0 {
        mask &= !0x04;
    }
    if (us_button_flags & RI_FLAG_BUTTON_4_DOWN) != 0 {
        mask |= 0x08;
    }
    if (us_button_flags & RI_FLAG_BUTTON_4_UP) != 0 {
        mask &= !0x08;
    }
    if (us_button_flags & RI_FLAG_BUTTON_5_DOWN) != 0 {
        mask |= 0x10;
    }
    if (us_button_flags & RI_FLAG_BUTTON_5_UP) != 0 {
        mask &= !0x10;
    }
    // `RAWMOUSE::usButtonData` is a single shared scalar; never duplicate it onto both axes if a
    // synthetic/quirky driver sets both `RI_MOUSE_WHEEL` and `RI_MOUSE_HWHEEL` together.
    let (wheel_y, wheel_x) = if (us_button_flags & RI_FLAG_WHEEL) != 0 {
        (us_button_data as i16, 0)
    } else if (us_button_flags & RI_FLAG_HWHEEL) != 0 {
        (0, us_button_data as i16)
    } else {
        (0, 0)
    };
    (mask, wheel_y, wheel_x)
}

/// Reason a window's relative mouse lock was automatically released by Win32 safety hooks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RelativeMouseReleaseReason {
    FocusLost,
    CancelMode,
    SizeMove,
    WindowDestroyed,
    SupersededByOtherWindow,
}

/// Asynchronous UI notification sent to GPUI when Win32 auto-releases Relative Mouse Lock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RelativeMouseUiEvent {
    AutoReleased {
        hwnd: isize,
        reason: RelativeMouseReleaseReason,
    },
}

/// Low-latency internal dispatch command drained on a dedicated Tokio task directly into
/// `DesktopSession::send_human_relative_mouse(...)`.
enum RelativeMouseDispatch {
    BindSession {
        hwnd: isize,
        session: Arc<DesktopSession>,
    },
    UnbindSession {
        hwnd: isize,
    },
    Input {
        hwnd: isize,
        sample: RelativeMouseSample,
    },
    ReleaseButtons {
        hwnd: isize,
    },
}

/// Lock-free per-HWND state owned by the ComCtl32 subclass (`dw_ref_data`) and the manager map.
struct RelativeMouseWindowState {
    hwnd_raw: isize,
    locked: AtomicBool,
    sensitivity_pct: AtomicU16,
    button_mask: AtomicU8,
    rem_x_bits: AtomicU32,
    rem_y_bits: AtomicU32,
    clip_left: AtomicI32,
    clip_top: AtomicI32,
    clip_right: AtomicI32,
    clip_bottom: AtomicI32,
    activity_flag: Arc<AtomicBool>,
    dispatch_tx: mpsc::UnboundedSender<RelativeMouseDispatch>,
    ui_tx: mpsc::UnboundedSender<RelativeMouseUiEvent>,
}

impl RelativeMouseWindowState {
    fn new(
        hwnd_raw: isize,
        sensitivity_pct: u16,
        activity_flag: Arc<AtomicBool>,
        dispatch_tx: mpsc::UnboundedSender<RelativeMouseDispatch>,
        ui_tx: mpsc::UnboundedSender<RelativeMouseUiEvent>,
    ) -> Self {
        Self {
            hwnd_raw,
            locked: AtomicBool::new(false),
            sensitivity_pct: AtomicU16::new(sensitivity_pct.clamp(
                RELATIVE_MOUSE_SENSITIVITY_MIN_PCT,
                RELATIVE_MOUSE_SENSITIVITY_MAX_PCT,
            )),
            button_mask: AtomicU8::new(0),
            rem_x_bits: AtomicU32::new(0.0f32.to_bits()),
            rem_y_bits: AtomicU32::new(0.0f32.to_bits()),
            clip_left: AtomicI32::new(0),
            clip_top: AtomicI32::new(0),
            clip_right: AtomicI32::new(0),
            clip_bottom: AtomicI32::new(0),
            activity_flag,
            dispatch_tx,
            ui_tx,
        }
    }

    fn set_clip_rect(&self, left: i32, top: i32, right: i32, bottom: i32) {
        self.clip_left.store(left, Ordering::Release);
        self.clip_top.store(top, Ordering::Release);
        self.clip_right.store(right, Ordering::Release);
        self.clip_bottom.store(bottom, Ordering::Release);
    }

    fn get_clip_rect(&self) -> (i32, i32, i32, i32) {
        (
            self.clip_left.load(Ordering::Acquire),
            self.clip_top.load(Ordering::Acquire),
            self.clip_right.load(Ordering::Acquire),
            self.clip_bottom.load(Ordering::Acquire),
        )
    }

    fn reset_motion_state(&self) {
        self.button_mask.store(0, Ordering::Release);
        self.rem_x_bits.store(0.0f32.to_bits(), Ordering::Relaxed);
        self.rem_y_bits.store(0.0f32.to_bits(), Ordering::Relaxed);
    }
}

struct RelativeMouseInner {
    windows: Mutex<HashMap<isize, Arc<RelativeMouseWindowState>>>,
    sensitivity_pct: AtomicU16,
    activity_flag: Arc<AtomicBool>,
    dispatch_tx: mpsc::UnboundedSender<RelativeMouseDispatch>,
    ui_tx: mpsc::UnboundedSender<RelativeMouseUiEvent>,
}

/// Cloneable handle shared between `VersyxDeskWorkbench` and pop-out `MonitorWindowView`s so all
/// windows coordinate single-owner Raw Input + `ClipCursor` lock state cleanly.
#[derive(Clone)]
pub struct RelativeMouseHandle {
    inner: Arc<RelativeMouseInner>,
}

/// Top-level owner held by `VersyxDeskWorkbench` whose `Drop` unconditionally releases any active
/// `ClipCursor` / Raw Input lock before process teardown.
pub struct RelativeMouseManager {
    handle: RelativeMouseHandle,
}

impl RelativeMouseManager {
    pub fn new(
        initial_sensitivity_pct: u16,
        tokio_rt: &tokio::runtime::Runtime,
    ) -> (Self, mpsc::UnboundedReceiver<RelativeMouseUiEvent>) {
        let (dispatch_tx, mut dispatch_rx) = mpsc::unbounded_channel::<RelativeMouseDispatch>();
        let (ui_tx, ui_rx) = mpsc::unbounded_channel::<RelativeMouseUiEvent>();

        // Dedicated non-blocking forwarder task: drains lock-free WM_INPUT packets straight into
        // `DesktopSession::send_human_relative_mouse` with zero GPUI frame-loop latency!
        tokio_rt.spawn(async move {
            let mut bound: HashMap<isize, Arc<DesktopSession>> = HashMap::new();
            while let Some(cmd) = dispatch_rx.recv().await {
                match cmd {
                    RelativeMouseDispatch::BindSession { hwnd, session } => {
                        bound.insert(hwnd, session);
                    }
                    RelativeMouseDispatch::UnbindSession { hwnd } => {
                        bound.remove(&hwnd);
                    }
                    RelativeMouseDispatch::Input { hwnd, sample } => {
                        if let Some(sess) = bound.get(&hwnd) {
                            let _ = sess.send_human_relative_mouse(
                                sample.dx,
                                sample.dy,
                                sample.button_mask,
                                sample.wheel_delta_y,
                                sample.wheel_delta_x,
                            );
                        }
                    }
                    RelativeMouseDispatch::ReleaseButtons { hwnd } => {
                        if let Some(sess) = bound.get(&hwnd) {
                            let _ = sess.release_human_relative_mouse_buttons();
                        }
                    }
                }
            }
        });

        let inner = Arc::new(RelativeMouseInner {
            windows: Mutex::new(HashMap::new()),
            sensitivity_pct: AtomicU16::new(initial_sensitivity_pct.clamp(
                RELATIVE_MOUSE_SENSITIVITY_MIN_PCT,
                RELATIVE_MOUSE_SENSITIVITY_MAX_PCT,
            )),
            activity_flag: Arc::new(AtomicBool::new(false)),
            dispatch_tx,
            ui_tx,
        });
        (
            Self {
                handle: RelativeMouseHandle { inner },
            },
            ui_rx,
        )
    }

    pub fn handle(&self) -> RelativeMouseHandle {
        self.handle.clone()
    }

    pub fn set_sensitivity_pct(&self, pct: u16) {
        self.handle.set_sensitivity_pct(pct);
    }

    pub fn is_window_locked(&self, hwnd: isize) -> bool {
        self.handle.is_window_locked(hwnd)
    }

    /// Consumes and returns whether raw mouse input activity occurred since the last poll
    /// (keeps Vault idle auto-lock from locking during mouse-only 3D/CAD orbiting).
    pub fn take_activity(&self) -> bool {
        self.handle.inner.activity_flag.swap(false, Ordering::AcqRel)
    }

    pub fn lock_window(
        &self,
        hwnd: isize,
        session: Arc<DesktopSession>,
        canvas_bounds: Option<Bounds<Pixels>>,
        scale_factor: f32,
    ) -> Result<(), String> {
        self.handle
            .lock_window(hwnd, session, canvas_bounds, scale_factor)
    }

    pub fn update_clip_rect(
        &self,
        hwnd: isize,
        canvas_bounds: Option<Bounds<Pixels>>,
        scale_factor: f32,
    ) {
        self.handle
            .update_clip_rect(hwnd, canvas_bounds, scale_factor);
    }

    pub fn unlock_window(&self, hwnd: isize) {
        self.handle.unlock_window(hwnd);
    }

    pub fn unlock_all(&self) {
        self.handle.unlock_all();
    }
}

impl Drop for RelativeMouseManager {
    fn drop(&mut self) {
        self.handle.unlock_all();
    }
}

impl RelativeMouseHandle {
    pub fn set_sensitivity_pct(&self, pct: u16) {
        let clamped = pct.clamp(
            RELATIVE_MOUSE_SENSITIVITY_MIN_PCT,
            RELATIVE_MOUSE_SENSITIVITY_MAX_PCT,
        );
        self.inner.sensitivity_pct.store(clamped, Ordering::Release);
        if let Ok(guard) = self.inner.windows.lock() {
            for state in guard.values() {
                let prev = state.sensitivity_pct.swap(clamped, Ordering::AcqRel);
                if prev != clamped {
                    state.rem_x_bits.store(0.0f32.to_bits(), Ordering::Relaxed);
                    state.rem_y_bits.store(0.0f32.to_bits(), Ordering::Relaxed);
                }
            }
        }
    }

    pub fn is_window_locked(&self, hwnd: isize) -> bool {
        if hwnd == 0 {
            return false;
        }
        self.inner
            .windows
            .lock()
            .ok()
            .and_then(|g| g.get(&hwnd).map(|s| s.locked.load(Ordering::Acquire)))
            .unwrap_or(false)
    }

    pub fn lock_window(
        &self,
        hwnd: isize,
        session: Arc<DesktopSession>,
        canvas_bounds: Option<Bounds<Pixels>>,
        scale_factor: f32,
    ) -> Result<(), String> {
        #[cfg(target_os = "windows")]
        {
            win32_impl::lock_window(&self.inner, hwnd, session, canvas_bounds, scale_factor)
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (hwnd, session, canvas_bounds, scale_factor);
            Err("Relative Mouse Lock is only supported on Windows.".into())
        }
    }

    pub fn update_clip_rect(
        &self,
        hwnd: isize,
        canvas_bounds: Option<Bounds<Pixels>>,
        scale_factor: f32,
    ) {
        #[cfg(target_os = "windows")]
        {
            win32_impl::update_clip_rect(&self.inner, hwnd, canvas_bounds, scale_factor);
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (hwnd, canvas_bounds, scale_factor);
        }
    }

    pub fn unlock_window(&self, hwnd: isize) {
        #[cfg(target_os = "windows")]
        {
            win32_impl::unlock_window(&self.inner, hwnd, None);
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = hwnd;
        }
    }

    pub fn unlock_all(&self) {
        #[cfg(target_os = "windows")]
        {
            win32_impl::unlock_all(&self.inner);
        }
    }
}

#[cfg(target_os = "windows")]
mod win32_impl {
    use super::*;
    use std::ffi::c_void;
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
    use windows::Win32::Graphics::Gdi::ClientToScreen;
    use windows::Win32::UI::HiDpi::GetDpiForWindow;
    use windows::Win32::UI::Input::{
        GetRawInputData, HRAWINPUT, RAWINPUT, RAWINPUTDEVICE, RAWINPUTDEVICE_FLAGS, RAWINPUTHEADER,
        RID_INPUT, RIDEV_REMOVE, RIM_TYPEMOUSE, RegisterRawInputDevices,
    };
    use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
    use windows::Win32::UI::WindowsAndMessaging::{
        ClipCursor, GetClientRect, GetCursorPos, GetForegroundWindow, SetCursorPos, WA_INACTIVE,
        WM_ACTIVATE, WM_CANCELMODE, WM_ENTERSIZEMOVE, WM_INPUT, WM_KILLFOCUS, WM_LBUTTONDBLCLK,
        WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDBLCLK, WM_MBUTTONDOWN, WM_MBUTTONUP,
        WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCDESTROY, WM_RBUTTONDBLCLK,
        WM_RBUTTONDOWN, WM_RBUTTONUP, WM_XBUTTONDBLCLK, WM_XBUTTONDOWN, WM_XBUTTONUP,
    };

    const REL_MOUSE_SUBCLASS_ID: usize = 0x5658_524D; // "VXRM"

    /// Weak reference to the shared window registry so `WM_NCDESTROY` removes destroyed HWNDs
    /// cleanly without holding cyclic strong refs.
    struct SubclassRefData {
        state: Arc<RelativeMouseWindowState>,
        inner: std::sync::Weak<RelativeMouseInner>,
    }

    fn release_lock_on_hwnd(
        state: &RelativeMouseWindowState,
        auto_reason: Option<RelativeMouseReleaseReason>,
    ) {
        if !state.locked.swap(false, Ordering::AcqRel) {
            return;
        }
        unsafe {
            let _ = ClipCursor(None);
            let rid = RAWINPUTDEVICE {
                usUsagePage: 0x01,
                usUsage: 0x02,
                dwFlags: RIDEV_REMOVE,
                hwndTarget: HWND::default(),
            };
            let _ = RegisterRawInputDevices(&[rid], std::mem::size_of::<RAWINPUTDEVICE>() as u32);
        }
        crate::keyboard_grab::set_window_os_cursor_hidden(state.hwnd_raw, false);
        let had_buttons = state.button_mask.swap(0, Ordering::AcqRel);
        state.rem_x_bits.store(0.0f32.to_bits(), Ordering::Relaxed);
        state.rem_y_bits.store(0.0f32.to_bits(), Ordering::Relaxed);
        if had_buttons != 0 {
            let _ = state
                .dispatch_tx
                .send(RelativeMouseDispatch::ReleaseButtons {
                    hwnd: state.hwnd_raw,
                });
        }
        let _ = state.dispatch_tx.send(RelativeMouseDispatch::UnbindSession {
            hwnd: state.hwnd_raw,
        });
        if let Some(reason) = auto_reason {
            let _ = state.ui_tx.send(RelativeMouseUiEvent::AutoReleased {
                hwnd: state.hwnd_raw,
                reason,
            });
        }
    }

    fn compute_screen_clip_rect(
        hwnd: HWND,
        canvas_bounds: Option<Bounds<Pixels>>,
        scale_factor: f32,
    ) -> Result<RECT, String> {
        let mut client = RECT::default();
        unsafe {
            GetClientRect(hwnd, &mut client)
                .map_err(|e| format!("Failed reading window client area: {e}"))?;
        }
        let mut client_tl = POINT {
            x: client.left,
            y: client.top,
        };
        let mut client_br = POINT {
            x: client.right,
            y: client.bottom,
        };
        unsafe {
            if !ClientToScreen(hwnd, &mut client_tl).as_bool()
                || !ClientToScreen(hwnd, &mut client_br).as_bool()
            {
                return Err("Failed converting window client area to screen coordinates.".into());
            }
        }
        let eff_scale = if scale_factor.is_finite() && scale_factor > 0.1 {
            scale_factor
        } else {
            let dpi = unsafe { GetDpiForWindow(hwnd) };
            if dpi > 0 { dpi as f32 / 96.0 } else { 1.0 }
        };
        let mut rect = if let Some(b) = canvas_bounds {
            let ox: f32 = b.origin.x.into();
            let oy: f32 = b.origin.y.into();
            let w: f32 = b.size.width.into();
            let h: f32 = b.size.height.into();
            let left = (ox * eff_scale).floor() as i32;
            let top = (oy * eff_scale).floor() as i32;
            let right = ((ox + w) * eff_scale).ceil() as i32;
            let bottom = ((oy + h) * eff_scale).ceil() as i32;
            let mut tl = POINT { x: left, y: top };
            let mut br = POINT {
                x: right,
                y: bottom,
            };
            unsafe {
                let _ = ClientToScreen(hwnd, &mut tl);
                let _ = ClientToScreen(hwnd, &mut br);
            }
            RECT {
                left: tl.x.clamp(client_tl.x, client_br.x),
                top: tl.y.clamp(client_tl.y, client_br.y),
                right: br.x.clamp(client_tl.x, client_br.x),
                bottom: br.y.clamp(client_tl.y, client_br.y),
            }
        } else {
            RECT {
                left: client_tl.x,
                top: client_tl.y,
                right: client_br.x,
                bottom: client_br.y,
            }
        };

        // DPI-scaled inset so the OS cursor stays strictly clear of window resize edges and the
        // 6-logical-px top-edge fullscreen pill hotzone at 100%, 150%, and 200%+ scaling.
        let scaled_inset_x = (4.0 * eff_scale).ceil().max(4.0) as i32;
        let scaled_inset_y = (8.0 * eff_scale).ceil().max(8.0) as i32;
        let inset_x = if rect.right - rect.left > scaled_inset_x.saturating_mul(4) {
            scaled_inset_x
        } else {
            0
        };
        let inset_y = if rect.bottom - rect.top > scaled_inset_y.saturating_mul(4) {
            scaled_inset_y
        } else {
            0
        };
        rect.left = rect.left.saturating_add(inset_x);
        rect.right = rect.right.saturating_sub(inset_x);
        rect.top = rect.top.saturating_add(inset_y);
        rect.bottom = rect.bottom.saturating_sub(inset_y);

        if rect.right <= rect.left || rect.bottom <= rect.top {
            rect = RECT {
                left: client_tl.x,
                top: client_tl.y,
                right: client_br.x,
                bottom: client_br.y,
            };
        }
        if rect.right <= rect.left || rect.bottom <= rect.top {
            return Err("Viewport window has empty bounds; cannot engage Relative Mouse Lock.".into());
        }
        Ok(rect)
    }

    fn recenter_cursor_if_near_edge(state: &RelativeMouseWindowState) {
        let (left, top, right, bottom) = state.get_clip_rect();
        let w = right - left;
        let h = bottom - top;
        if w <= 2 || h <= 2 {
            return;
        }
        let cx = left + w / 2;
        let cy = top + h / 2;
        let mut pt = POINT::default();
        if unsafe { GetCursorPos(&mut pt) }.is_err() {
            return;
        }
        let margin_x = (w / 4).clamp(1, 32);
        let margin_y = (h / 4).clamp(1, 32);
        if pt.x <= left + margin_x
            || pt.x >= right - margin_x
            || pt.y <= top + margin_y
            || pt.y >= bottom - margin_y
        {
            unsafe {
                let _ = SetCursorPos(cx, cy);
            }
        }
    }

    /// Lock-free ComCtl32 subclass proc: handles `WM_INPUT` without any mutex or GPUI borrow and
    /// unconditionally releases `ClipCursor` + Raw Input on focus loss / cancel / destroy.
    unsafe extern "system" fn rel_mouse_subclass_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        _uid_subclass: usize,
        dw_ref_data: usize,
    ) -> LRESULT {
        if dw_ref_data != 0 {
            // SAFETY: `dw_ref_data` is a `Box<SubclassRefData>` owned by this subclass until
            // `RemoveWindowSubclass` executes in `WM_NCDESTROY` below.
            let ref_data = unsafe { &*(dw_ref_data as *const SubclassRefData) };
            let state = &ref_data.state;
            match msg {
                WM_INPUT => {
                    if state.locked.load(Ordering::Acquire) {
                        let mut raw = RAWINPUT::default();
                        let mut size = std::mem::size_of::<RAWINPUT>() as u32;
                        let header_size = std::mem::size_of::<RAWINPUTHEADER>() as u32;
                        let copied = unsafe {
                            GetRawInputData(
                                HRAWINPUT(lparam.0 as *mut c_void),
                                RID_INPUT,
                                Some(&mut raw as *mut RAWINPUT as *mut c_void),
                                &mut size,
                                header_size,
                            )
                        };
                        if copied != u32::MAX
                            && copied >= header_size
                            && raw.header.dwType == RIM_TYPEMOUSE.0
                        {
                            let mouse = unsafe { raw.data.mouse };
                            if (mouse.usFlags.0 & RAW_MOUSE_MOVE_ABSOLUTE) == 0 {
                                let sens = state.sensitivity_pct.load(Ordering::Acquire);
                                let prev_rx = f32::from_bits(state.rem_x_bits.load(Ordering::Relaxed));
                                let prev_ry = f32::from_bits(state.rem_y_bits.load(Ordering::Relaxed));
                                let (dx, next_rx) =
                                    scale_axis_with_remainder(mouse.lLastX, sens, prev_rx);
                                let (dy, next_ry) =
                                    scale_axis_with_remainder(mouse.lLastY, sens, prev_ry);
                                state.rem_x_bits.store(next_rx.to_bits(), Ordering::Relaxed);
                                state.rem_y_bits.store(next_ry.to_bits(), Ordering::Relaxed);

                                let (btn_flags, btn_data) = unsafe {
                                    (
                                        mouse.Anonymous.Anonymous.usButtonFlags,
                                        mouse.Anonymous.Anonymous.usButtonData,
                                    )
                                };
                                let prev_mask = state.button_mask.load(Ordering::Acquire);
                                let (next_mask, wheel_y, wheel_x) =
                                    apply_raw_mouse_button_flags(prev_mask, btn_flags, btn_data);
                                if next_mask != prev_mask {
                                    state.button_mask.store(next_mask, Ordering::Release);
                                }

                                if dx != 0
                                    || dy != 0
                                    || next_mask != prev_mask
                                    || wheel_y != 0
                                    || wheel_x != 0
                                {
                                    state.activity_flag.store(true, Ordering::Relaxed);
                                    let _ = state.dispatch_tx.send(RelativeMouseDispatch::Input {
                                        hwnd: state.hwnd_raw,
                                        sample: RelativeMouseSample {
                                            dx,
                                            dy,
                                            button_mask: next_mask,
                                            wheel_delta_y: wheel_y,
                                            wheel_delta_x: wheel_x,
                                        },
                                    });
                                }
                                if mouse.lLastX != 0 || mouse.lLastY != 0 {
                                    recenter_cursor_if_near_edge(state);
                                }
                            }
                        }
                    }
                    // MSDN requires calling `DefWindowProc` (`DefSubclassProc`) for `WM_INPUT`
                    // so Windows performs required cleanup on the `HRAWINPUT` handle.
                    return unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
                }
                WM_MOUSEMOVE
                | WM_LBUTTONDOWN
                | WM_LBUTTONUP
                | WM_LBUTTONDBLCLK
                | WM_RBUTTONDOWN
                | WM_RBUTTONUP
                | WM_RBUTTONDBLCLK
                | WM_MBUTTONDOWN
                | WM_MBUTTONUP
                | WM_MBUTTONDBLCLK
                | WM_XBUTTONDOWN
                | WM_XBUTTONUP
                | WM_XBUTTONDBLCLK
                | WM_MOUSEWHEEL
                | WM_MOUSEHWHEEL => {
                    if state.locked.load(Ordering::Acquire) {
                        // Swallow legacy Win32 client mouse messages while locked so the hidden
                        // clipped cursor can never trigger blind clicks/hovers on GPUI overlays
                        // (Approvals, Fullscreen Pill, Side-by-Side headers) or 1000 Hz hit-tests.
                        return LRESULT(0);
                    }
                }
                WM_KILLFOCUS => {
                    release_lock_on_hwnd(state, Some(RelativeMouseReleaseReason::FocusLost));
                }
                WM_CANCELMODE => {
                    release_lock_on_hwnd(state, Some(RelativeMouseReleaseReason::CancelMode));
                }
                WM_ENTERSIZEMOVE => {
                    release_lock_on_hwnd(state, Some(RelativeMouseReleaseReason::SizeMove));
                }
                WM_ACTIVATE => {
                    if ((wparam.0 & 0xFFFF) as u32) == WA_INACTIVE {
                        release_lock_on_hwnd(state, Some(RelativeMouseReleaseReason::FocusLost));
                    }
                }
                WM_NCDESTROY => {
                    release_lock_on_hwnd(state, Some(RelativeMouseReleaseReason::WindowDestroyed));
                    if let Some(inner) = ref_data.inner.upgrade()
                        && let Ok(mut guard) = inner.windows.lock()
                    {
                        guard.remove(&state.hwnd_raw);
                    }
                    // Remove subclass BEFORE calling `DefSubclassProc` so ComCtl32 can never
                    // re-enter this proc during teardown prior to reclaiming `Box<SubclassRefData>`.
                    unsafe {
                        let _ = RemoveWindowSubclass(
                            hwnd,
                            Some(rel_mouse_subclass_proc),
                            REL_MOUSE_SUBCLASS_ID,
                        );
                    }
                    let res = unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
                    // SAFETY: Reclaims the single `Box<SubclassRefData>` installed by `ensure_window_state`
                    // after `RemoveWindowSubclass` guarantees this proc will never execute again.
                    unsafe {
                        drop(Box::from_raw(dw_ref_data as *mut SubclassRefData));
                    }
                    return res;
                }
                _ => {}
            }
        }
        unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
    }

    fn ensure_window_state(
        inner: &Arc<RelativeMouseInner>,
        hwnd_raw: isize,
    ) -> Result<Arc<RelativeMouseWindowState>, String> {
        let mut guard = inner
            .windows
            .lock()
            .map_err(|_| "Relative mouse state mutex poisoned".to_string())?;
        if let Some(existing) = guard.get(&hwnd_raw) {
            return Ok(Arc::clone(existing));
        }
        let state = Arc::new(RelativeMouseWindowState::new(
            hwnd_raw,
            inner.sensitivity_pct.load(Ordering::Acquire),
            inner.activity_flag.clone(),
            inner.dispatch_tx.clone(),
            inner.ui_tx.clone(),
        ));
        let boxed = Box::new(SubclassRefData {
            state: Arc::clone(&state),
            inner: Arc::downgrade(inner),
        });
        let ref_ptr = Box::into_raw(boxed) as usize;
        let hwnd = HWND(hwnd_raw as *mut c_void);
        let installed = unsafe {
            SetWindowSubclass(
                hwnd,
                Some(rel_mouse_subclass_proc),
                REL_MOUSE_SUBCLASS_ID,
                ref_ptr,
            )
            .as_bool()
        };
        if !installed {
            unsafe {
                drop(Box::from_raw(ref_ptr as *mut SubclassRefData));
            }
            return Err("Failed installing Win32 Raw Input window subclass.".into());
        }
        guard.insert(hwnd_raw, Arc::clone(&state));
        Ok(state)
    }

    pub fn lock_window(
        inner: &Arc<RelativeMouseInner>,
        hwnd_raw: isize,
        session: Arc<DesktopSession>,
        canvas_bounds: Option<Bounds<Pixels>>,
        scale_factor: f32,
    ) -> Result<(), String> {
        if hwnd_raw == 0 {
            return Err("Window handle unavailable for Relative Mouse Lock.".into());
        }
        let hwnd = HWND(hwnd_raw as *mut c_void);
        if unsafe { GetForegroundWindow() } != hwnd {
            return Err("Focus the remote viewport window to engage Relative Mouse Lock.".into());
        }

        // Enforce single-window Raw Input / ClipCursor ownership across main & pop-out windows.
        let others: Vec<Arc<RelativeMouseWindowState>> = inner
            .windows
            .lock()
            .map(|g| {
                g.iter()
                    .filter(|(k, _)| **k != hwnd_raw)
                    .map(|(_, v)| Arc::clone(v))
                    .collect()
            })
            .unwrap_or_default();
        for other in others {
            release_lock_on_hwnd(
                &other,
                Some(RelativeMouseReleaseReason::SupersededByOtherWindow),
            );
        }

        let rect = compute_screen_clip_rect(hwnd, canvas_bounds, scale_factor)?;
        let state = ensure_window_state(inner, hwnd_raw)?;
        state.sensitivity_pct.store(
            inner.sensitivity_pct.load(Ordering::Acquire),
            Ordering::Release,
        );
        state.reset_motion_state();
        state.set_clip_rect(rect.left, rect.top, rect.right, rect.bottom);

        let _ = state.dispatch_tx.send(RelativeMouseDispatch::BindSession {
            hwnd: hwnd_raw,
            session,
        });

        let rid = RAWINPUTDEVICE {
            usUsagePage: 0x01,
            usUsage: 0x02,
            dwFlags: RAWINPUTDEVICE_FLAGS(0),
            hwndTarget: hwnd,
        };
        if let Err(err) = unsafe {
            RegisterRawInputDevices(&[rid], std::mem::size_of::<RAWINPUTDEVICE>() as u32)
        } {
            let _ = state.dispatch_tx.send(RelativeMouseDispatch::UnbindSession {
                hwnd: hwnd_raw,
            });
            return Err(format!("RegisterRawInputDevices failed: {err}"));
        }

        state.locked.store(true, Ordering::Release);
        if let Err(err) = unsafe { ClipCursor(Some(&rect)) } {
            release_lock_on_hwnd(&state, None);
            return Err(format!("ClipCursor failed: {err}"));
        }

        let cx = rect.left + (rect.right - rect.left) / 2;
        let cy = rect.top + (rect.bottom - rect.top) / 2;
        unsafe {
            let _ = SetCursorPos(cx, cy);
        }
        crate::keyboard_grab::set_window_os_cursor_hidden(hwnd_raw, true);
        Ok(())
    }

    pub fn update_clip_rect(
        inner: &Arc<RelativeMouseInner>,
        hwnd_raw: isize,
        canvas_bounds: Option<Bounds<Pixels>>,
        scale_factor: f32,
    ) {
        if hwnd_raw == 0 {
            return;
        }
        let state_opt = inner
            .windows
            .lock()
            .ok()
            .and_then(|g| g.get(&hwnd_raw).cloned());
        let Some(state) = state_opt else {
            return;
        };
        if !state.locked.load(Ordering::Acquire) {
            return;
        }
        let hwnd = HWND(hwnd_raw as *mut c_void);
        if let Ok(rect) = compute_screen_clip_rect(hwnd, canvas_bounds, scale_factor) {
            let prev = state.get_clip_rect();
            let next = (rect.left, rect.top, rect.right, rect.bottom);
            if prev != next {
                state.set_clip_rect(rect.left, rect.top, rect.right, rect.bottom);
                unsafe {
                    let _ = ClipCursor(Some(&rect));
                }
            }
        }
    }

    pub fn unlock_window(
        inner: &Arc<RelativeMouseInner>,
        hwnd_raw: isize,
        reason: Option<RelativeMouseReleaseReason>,
    ) {
        if hwnd_raw == 0 {
            return;
        }
        let state_opt = inner
            .windows
            .lock()
            .ok()
            .and_then(|g| g.get(&hwnd_raw).cloned());
        if let Some(state) = state_opt {
            release_lock_on_hwnd(&state, reason);
        }
    }

    pub fn unlock_all(inner: &Arc<RelativeMouseInner>) {
        let states: Vec<Arc<RelativeMouseWindowState>> = inner
            .windows
            .lock()
            .map(|g| g.values().cloned().collect())
            .unwrap_or_default();
        for state in states {
            release_lock_on_hwnd(&state, None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scaler_100_percent_is_bit_exact_and_clamped() {
        let mut scaler = RelativeMouseScaler::new(100);
        assert_eq!(scaler.scale_delta(1, -1), (1, -1));
        assert_eq!(scaler.scale_delta(500, -250), (500, -250));
        assert_eq!(
            scaler.scale_delta(i32::MAX, i32::MIN),
            (RELATIVE_MOUSE_DELTA_MAX, -RELATIVE_MOUSE_DELTA_MAX)
        );
    }

    #[test]
    fn scaler_fractional_sensitivity_accumulates_without_drift() {
        // 0.5x sensitivity: four 1-count micro-movements must total exactly 2 (never lost to 0)
        let mut half = RelativeMouseScaler::new(50);
        let mut sum_x = 0;
        let mut sum_y = 0;
        for _ in 0..4 {
            let (dx, dy) = half.scale_delta(1, -1);
            sum_x += dx;
            sum_y += dy;
        }
        assert_eq!(sum_x, 2);
        assert_eq!(sum_y, -2);

        // 1.5x sensitivity: two 1-count micro-movements must yield 1 then 2 (total 3)
        let mut sesqui = RelativeMouseScaler::new(150);
        assert_eq!(sesqui.scale_delta(1, -1), (1, -1));
        assert_eq!(sesqui.scale_delta(1, -1), (2, -2));

        // 2.0x sensitivity: doubles cleanly
        let mut dbl = RelativeMouseScaler::new(200);
        assert_eq!(dbl.scale_delta(3, -4), (6, -8));

        // Clamping out-of-range sensitivity percentages
        let low = RelativeMouseScaler::new(1);
        assert_eq!(low.sensitivity_pct(), RELATIVE_MOUSE_SENSITIVITY_MIN_PCT);
        let high = RelativeMouseScaler::new(999);
        assert_eq!(high.sensitivity_pct(), RELATIVE_MOUSE_SENSITIVITY_MAX_PCT);
    }

    #[test]
    fn raw_mouse_maps_all_5_buttons_wheels_and_ignores_absolute_packets() {
        let mut scaler = RelativeMouseScaler::new(100);

        // Absolute touch/pen emulation must be ignored completely
        assert!(
            scaler
                .process_raw_mouse(RAW_MOUSE_MOVE_ABSOLUTE, 500, 500, RI_FLAG_LEFT_DOWN, 0)
                .is_none()
        );
        assert_eq!(scaler.button_mask(), 0);

        // Note Win32 RI_MOUSE_RIGHT (0x04) maps to Versyx bit 0x04, RI_MOUSE_MIDDLE (0x10) maps to 0x02!
        let s1 = scaler
            .process_raw_mouse(
                0,
                12,
                -8,
                RI_FLAG_LEFT_DOWN | RI_FLAG_MIDDLE_DOWN | RI_FLAG_BUTTON_4_DOWN,
                0,
            )
            .expect("expected sample");
        assert_eq!(
            s1,
            RelativeMouseSample {
                dx: 12,
                dy: -8,
                button_mask: 0x01 | 0x02 | 0x08,
                wheel_delta_y: 0,
                wheel_delta_x: 0,
            }
        );

        let s2 = scaler
            .process_raw_mouse(
                0,
                0,
                0,
                RI_FLAG_RIGHT_DOWN | RI_FLAG_BUTTON_5_DOWN | RI_FLAG_WHEEL,
                (-120i16) as u16,
            )
            .expect("expected sample");
        assert_eq!(
            s2,
            RelativeMouseSample {
                dx: 0,
                dy: 0,
                button_mask: 0x1F,
                wheel_delta_y: -120,
                wheel_delta_x: 0,
            }
        );

        let s3 = scaler
            .process_raw_mouse(
                0,
                0,
                0,
                RI_FLAG_LEFT_UP
                    | RI_FLAG_MIDDLE_UP
                    | RI_FLAG_RIGHT_UP
                    | RI_FLAG_BUTTON_4_UP
                    | RI_FLAG_BUTTON_5_UP
                    | RI_FLAG_HWHEEL,
                120u16,
            )
            .expect("expected sample");
        assert_eq!(
            s3,
            RelativeMouseSample {
                dx: 0,
                dy: 0,
                button_mask: 0x00,
                wheel_delta_y: 0,
                wheel_delta_x: 120,
            }
        );

        // Zero-delta packet with no button or wheel change returns None
        assert!(scaler.process_raw_mouse(0, 0, 0, 0, 0).is_none());

        // Setting both WHEEL and HWHEEL together must not duplicate usButtonData onto both axes
        let (_, wy, wx) =
            apply_raw_mouse_button_flags(0, RI_FLAG_WHEEL | RI_FLAG_HWHEEL, 120u16);
        assert_eq!((wy, wx), (120, 0));
    }
}
