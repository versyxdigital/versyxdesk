//! Windows Ink Stylus (`WM_POINTER*` / `PT_PEN`) interception and forwarding manager.
//!
//! Design invariants:
//! - Strictly filters for `PT_PEN` pointers via `GetPointerType` before touching any canvas target
//!   state, leaving standard mouse, touch, and Direct Manipulation precision trackpad gestures
//!   100% untouched (zero locks when disabled or on non-pen messages).
//! - Canvas-scoped hit testing: stylus hover/taps over TopBar, Sidebar, modals, or window chrome
//!   fall straight through to `DefSubclassProc` so local GPUI controls remain natively clickable
//!   with a pen. Once a stylus contact (`Down`) begins inside a remote canvas target, in-flight
//!   contact samples clamp smoothly to that monitor's bounds until `Up` / `Cancel` so strokes
//!   never get stuck when dragging past a canvas border.
//! - Uses `GetPointerPenInfoHistory` on `WM_POINTERUPDATE` (capped at `MAX_PEN_HISTORY = 16`,
//!   iterated oldest→newest) with `GetPointerPenInfo` fallback for high-frequency ink fidelity.
//! - Zero GPUI `RefCell` borrows inside the ComCtl32 subclass: validated `NativePenEvent`s are
//!   pushed onto an unbounded MPSC channel drained directly into `DesktopSession::send_human_pen`
//!   (and `release_human_pen` on teardown/blur/capture-change) on a dedicated Tokio task.
//! - Calls `RemoveWindowSubclass` BEFORE `DefSubclassProc` on `WM_NCDESTROY` before reclaiming
//!   the heap-allocated subclass context.

use gpui::{Bounds, Pixels};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;
use versyxdesk_core::desktop::native_proto::{
    NativePenEvent, PEN_FLAG_BARREL, PEN_FLAG_ERASER, PEN_FLAG_INVERTED, PEN_PRESSURE_MAX,
    PEN_ROTATION_MAX, PEN_TILT_MAX, PenPhase,
};
use versyxdesk_core::desktop::session_manager::DesktopSession;

/// Maximum coalesced `GetPointerPenInfoHistory` samples drained per `WM_POINTERUPDATE`.
pub const MAX_PEN_HISTORY: usize = 16;

/// Default stylus pressure (`50%`) synthesized when an in-contact passive pen omits `PEN_MASK_PRESSURE`.
pub const DEFAULT_PASSIVE_PEN_PRESSURE: u16 = 512;

/// Portable Win32 `PEN_FLAG_*` bitmasks (kept platform-independent for unit tests).
pub const WIN32_PEN_FLAG_BARREL: u32 = 0x0000_0001;
pub const WIN32_PEN_FLAG_INVERTED: u32 = 0x0000_0002;
pub const WIN32_PEN_FLAG_ERASER: u32 = 0x0000_0004;

/// Portable Win32 `PEN_MASK_*` bitmasks (kept platform-independent for unit tests).
pub const WIN32_PEN_MASK_PRESSURE: u32 = 0x0000_0001;
pub const WIN32_PEN_MASK_ROTATION: u32 = 0x0000_0002;
pub const WIN32_PEN_MASK_TILT_X: u32 = 0x0000_0004;
pub const WIN32_PEN_MASK_TILT_Y: u32 = 0x0000_0008;

/// Portable Win32 `POINTER_FLAG_*` bitmasks relevant to pen contact classification.
pub const WIN32_POINTER_FLAG_INCONTACT: u32 = 0x0000_0004;
pub const WIN32_POINTER_FLAG_CANCELED: u32 = 0x0000_8000;

/// Portable Win32 `WM_POINTER*` message IDs.
pub const WIN32_WM_POINTERUPDATE: u32 = 0x0245;
pub const WIN32_WM_POINTERDOWN: u32 = 0x0246;
pub const WIN32_WM_POINTERUP: u32 = 0x0247;
pub const WIN32_WM_POINTERENTER: u32 = 0x0249;
pub const WIN32_WM_POINTERLEAVE: u32 = 0x024A;

/// Logical-pixel remote desktop canvas rectangle inside a GPUI window for pen hit-testing.
///
/// Separates the unclipped layout rect `(origin_x, origin_y, width, height)` (used for pixel-exact
/// remote coordinate mapping, including scrolled `ScaleMode::Native` 1:1 canvases) from the
/// visible viewport clip rect `[clip_min_x..=clip_max_x] × [clip_min_y..=clip_max_y]` (used by
/// `contains()` so off-screen portions underneath Sidebar/TopBar chrome never hijack stylus taps).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PenCanvasTarget {
    pub monitor_index: u32,
    pub origin_x: f32,
    pub origin_y: f32,
    pub width: f32,
    pub height: f32,
    pub clip_min_x: f32,
    pub clip_min_y: f32,
    pub clip_max_x: f32,
    pub clip_max_y: f32,
    pub exclude_rects: [Option<(f32, f32, f32, f32)>; 5],
    pub remote_w: u32,
    pub remote_h: u32,
}

impl PenCanvasTarget {
    pub fn from_gpui_bounds_clipped(
        monitor_index: u32,
        bounds: Bounds<Pixels>,
        clip_bounds: Option<Bounds<Pixels>>,
        exclude_rects: [Option<(f32, f32, f32, f32)>; 5],
        remote_w: u32,
        remote_h: u32,
    ) -> Option<Self> {
        let ox: f32 = bounds.origin.x.into();
        let oy: f32 = bounds.origin.y.into();
        let w: f32 = bounds.size.width.into();
        let h: f32 = bounds.size.height.into();
        if !ox.is_finite()
            || !oy.is_finite()
            || !w.is_finite()
            || !h.is_finite()
            || w <= 1.0
            || h <= 1.0
            || remote_w == 0
            || remote_h == 0
        {
            return None;
        }
        let mut clip_min_x = ox;
        let mut clip_min_y = oy;
        let mut clip_max_x = ox + w;
        let mut clip_max_y = oy + h;
        if let Some(clip) = clip_bounds {
            let cx: f32 = clip.origin.x.into();
            let cy: f32 = clip.origin.y.into();
            let cw: f32 = clip.size.width.into();
            let ch: f32 = clip.size.height.into();
            if cx.is_finite() && cy.is_finite() && cw.is_finite() && ch.is_finite() && cw > 0.5 && ch > 0.5 {
                clip_min_x = clip_min_x.max(cx);
                clip_min_y = clip_min_y.max(cy);
                clip_max_x = clip_max_x.min(cx + cw);
                clip_max_y = clip_max_y.min(cy + ch);
            }
        }
        if clip_max_x <= clip_min_x + 0.5 || clip_max_y <= clip_min_y + 0.5 {
            return None;
        }
        Some(Self {
            monitor_index,
            origin_x: ox,
            origin_y: oy,
            width: w,
            height: h,
            clip_min_x,
            clip_min_y,
            clip_max_x,
            clip_max_y,
            exclude_rects,
            remote_w,
            remote_h,
        })
    }

    pub fn contains(&self, logical_x: f32, logical_y: f32) -> bool {
        if logical_x < self.clip_min_x
            || logical_y < self.clip_min_y
            || logical_x > self.clip_max_x
            || logical_y > self.clip_max_y
        {
            return false;
        }
        for (ex0, ey0, ex1, ey1) in self.exclude_rects.into_iter().flatten() {
            if logical_x >= ex0 && logical_x <= ex1 && logical_y >= ey0 && logical_y <= ey1 {
                return false;
            }
        }
        true
    }

    pub fn map_clamped(&self, logical_x: f32, logical_y: f32) -> (i32, i32) {
        let nx = ((logical_x - self.origin_x) / self.width).clamp(0.0, 1.0);
        let ny = ((logical_y - self.origin_y) / self.height).clamp(0.0, 1.0);
        let max_x = self.remote_w.saturating_sub(1) as f32;
        let max_y = self.remote_h.saturating_sub(1) as f32;
        ((nx * max_x).round() as i32, (ny * max_y).round() as i32)
    }
}

/// Maps a client-logical pointer position onto an eligible remote monitor target.
///
/// - When `active_monitor` is `Some(mon)` (an in-flight contact stroke), strictly clamps to that
///   monitor's target rectangle so fast strokes exiting the canvas edge finish cleanly without
///   jumping across displays or stranding the pen tip down.
/// - Otherwise performs strict bounds hit-testing across `targets` so clicks on TopBar/Sidebar
///   or surrounding chrome fall through to native GPUI handling.
pub fn hit_test_pen_targets(
    logical_x: f32,
    logical_y: f32,
    targets: &[PenCanvasTarget],
    active_monitor: Option<u32>,
) -> Option<(u32, i32, i32)> {
    if !logical_x.is_finite() || !logical_y.is_finite() {
        return None;
    }
    if let Some(mon) = active_monitor {
        let target = targets.iter().find(|t| t.monitor_index == mon)?;
        let (rx, ry) = target.map_clamped(logical_x, logical_y);
        return Some((target.monitor_index, rx, ry));
    }
    let target = targets.iter().find(|t| t.contains(logical_x, logical_y))?;
    let (rx, ry) = target.map_clamped(logical_x, logical_y);
    Some((target.monitor_index, rx, ry))
}

/// Converts Win32 `POINTER_PEN_INFO::penFlags` to Versyx Native v2 wire flags.
#[inline]
pub fn win32_pen_flags_to_wire(win_pen_flags: u32) -> u8 {
    let mut out = 0u8;
    if (win_pen_flags & WIN32_PEN_FLAG_BARREL) != 0 {
        out |= PEN_FLAG_BARREL;
    }
    if (win_pen_flags & WIN32_PEN_FLAG_INVERTED) != 0 {
        out |= PEN_FLAG_INVERTED;
    }
    if (win_pen_flags & WIN32_PEN_FLAG_ERASER) != 0 {
        out |= PEN_FLAG_ERASER;
    }
    out
}

/// Extracts bounded `(pressure, tilt_x, tilt_y, rotation)` from Win32 `POINTER_PEN_INFO` fields.
#[inline]
pub fn extract_pen_metrics(
    phase: PenPhase,
    pen_mask: u32,
    raw_pressure: u32,
    raw_tilt_x: i32,
    raw_tilt_y: i32,
    raw_rotation: u32,
) -> (u16, i8, i8, u16) {
    let in_contact = matches!(phase, PenPhase::Down | PenPhase::Move);
    let pressure = if (pen_mask & WIN32_PEN_MASK_PRESSURE) != 0 {
        raw_pressure.min(u32::from(PEN_PRESSURE_MAX)) as u16
    } else if in_contact {
        DEFAULT_PASSIVE_PEN_PRESSURE
    } else {
        0
    };
    let tilt_x = if (pen_mask & WIN32_PEN_MASK_TILT_X) != 0 {
        raw_tilt_x.clamp(-i32::from(PEN_TILT_MAX), i32::from(PEN_TILT_MAX)) as i8
    } else {
        0
    };
    let tilt_y = if (pen_mask & WIN32_PEN_MASK_TILT_Y) != 0 {
        raw_tilt_y.clamp(-i32::from(PEN_TILT_MAX), i32::from(PEN_TILT_MAX)) as i8
    } else {
        0
    };
    let rotation = if (pen_mask & WIN32_PEN_MASK_ROTATION) != 0 {
        (raw_rotation % 360).min(u32::from(PEN_ROTATION_MAX)) as u16
    } else {
        0
    };
    (pressure, tilt_x, tilt_y, rotation)
}

/// Maps a Win32 `WM_POINTER*` message ID and `POINTER_INFO::pointerFlags` to a `PenPhase`.
#[inline]
pub fn classify_pen_phase(msg: u32, pointer_flags: u32) -> Option<PenPhase> {
    if (pointer_flags & WIN32_POINTER_FLAG_CANCELED) != 0 {
        return Some(PenPhase::Cancel);
    }
    let in_contact = (pointer_flags & WIN32_POINTER_FLAG_INCONTACT) != 0;
    match msg {
        WIN32_WM_POINTERENTER => Some(PenPhase::HoverEnter),
        WIN32_WM_POINTERLEAVE => Some(PenPhase::HoverLeave),
        WIN32_WM_POINTERDOWN => Some(PenPhase::Down),
        WIN32_WM_POINTERUP => Some(PenPhase::Up),
        WIN32_WM_POINTERUPDATE => {
            if in_contact {
                Some(PenPhase::Move)
            } else {
                Some(PenPhase::HoverMove)
            }
        }
        _ => None,
    }
}

enum PenDispatch {
    BindSession {
        hwnd: isize,
        session: Arc<DesktopSession>,
    },
    UnbindSession {
        hwnd: isize,
    },
    Event {
        hwnd: isize,
        event: NativePenEvent,
    },
    Cancel {
        hwnd: isize,
        monitor_index: u32,
        x: i32,
        y: i32,
    },
}

#[derive(Default)]
struct PenWindowMutable {
    bound_session_id: Option<String>,
    allowed_monitors: Vec<u32>,
    targets: Vec<PenCanvasTarget>,
    scale_factor: f32,
    /// `(pointer_id, monitor_index, last_x, last_y)` for an in-flight stylus contact stroke.
    active_contact: Option<(u32, u32, i32, i32)>,
    /// `(pointer_id, monitor_index, last_x, last_y)` while hovering inside a remote canvas.
    hovered_pointer: Option<(u32, u32, i32, i32)>,
}

struct PenWindowState {
    hwnd_raw: isize,
    enabled: AtomicBool,
    mutable: Mutex<PenWindowMutable>,
    activity_flag: Arc<AtomicBool>,
    stylus_detected: Arc<AtomicBool>,
    dispatch_tx: mpsc::UnboundedSender<PenDispatch>,
}

impl PenWindowState {
    fn new(
        hwnd_raw: isize,
        activity_flag: Arc<AtomicBool>,
        stylus_detected: Arc<AtomicBool>,
        dispatch_tx: mpsc::UnboundedSender<PenDispatch>,
    ) -> Self {
        Self {
            hwnd_raw,
            enabled: AtomicBool::new(false),
            mutable: Mutex::new(PenWindowMutable {
                scale_factor: 1.0,
                ..Default::default()
            }),
            activity_flag,
            stylus_detected,
            dispatch_tx,
        }
    }

    fn cancel_active_or_hover_locked(&self, st: &mut PenWindowMutable) {
        if let Some((_, mon, x, y)) = st.active_contact.take() {
            let _ = self.dispatch_tx.send(PenDispatch::Cancel {
                hwnd: self.hwnd_raw,
                monitor_index: mon,
                x,
                y,
            });
        }
        if let Some((_, mon, x, y)) = st.hovered_pointer.take() {
            let _ = self.dispatch_tx.send(PenDispatch::Event {
                hwnd: self.hwnd_raw,
                event: NativePenEvent {
                    monitor_index: mon,
                    x,
                    y,
                    phase: PenPhase::HoverLeave,
                    pen_flags: 0,
                    pressure: 0,
                    tilt_x: 0,
                    tilt_y: 0,
                    rotation: 0,
                },
            });
        }
    }
}

struct PenInputInner {
    windows: Mutex<HashMap<isize, Arc<PenWindowState>>>,
    activity_flag: Arc<AtomicBool>,
    stylus_detected: Arc<AtomicBool>,
    dispatch_tx: mpsc::UnboundedSender<PenDispatch>,
}

/// Cloneable handle shared between `VersyxDeskWorkbench` and secondary pop-out `MonitorWindowView`s.
#[derive(Clone)]
pub struct PenInputHandle {
    inner: Arc<PenInputInner>,
}

/// Top-level owner held by `VersyxDeskWorkbench` whose `Drop` cleanly disables & releases all windows.
pub struct PenInputManager {
    handle: PenInputHandle,
}

impl PenInputManager {
    pub fn new(tokio_rt: &tokio::runtime::Runtime) -> Self {
        let (dispatch_tx, mut dispatch_rx) = mpsc::unbounded_channel::<PenDispatch>();

        tokio_rt.spawn(async move {
            let mut bound: HashMap<isize, Arc<DesktopSession>> = HashMap::new();
            while let Some(cmd) = dispatch_rx.recv().await {
                match cmd {
                    PenDispatch::BindSession { hwnd, session } => {
                        bound.insert(hwnd, session);
                    }
                    PenDispatch::UnbindSession { hwnd } => {
                        bound.remove(&hwnd);
                    }
                    PenDispatch::Event { hwnd, event } => {
                        if let Some(sess) = bound.get(&hwnd) {
                            let _ = sess.send_human_pen(event);
                        }
                    }
                    PenDispatch::Cancel {
                        hwnd,
                        monitor_index,
                        x,
                        y,
                    } => {
                        if let Some(sess) = bound.get(&hwnd) {
                            let _ = sess.release_human_pen(monitor_index, x, y);
                        }
                    }
                }
            }
        });

        let inner = Arc::new(PenInputInner {
            windows: Mutex::new(HashMap::new()),
            activity_flag: Arc::new(AtomicBool::new(false)),
            stylus_detected: Arc::new(AtomicBool::new(false)),
            dispatch_tx,
        });
        Self {
            handle: PenInputHandle { inner },
        }
    }

    pub fn handle(&self) -> PenInputHandle {
        self.handle.clone()
    }

    pub fn sync_window(
        &self,
        hwnd: isize,
        session: Option<Arc<DesktopSession>>,
        allowed_monitors: &[u32],
        targets: &[PenCanvasTarget],
        scale_factor: f32,
    ) {
        self.handle
            .sync_window(hwnd, session, allowed_monitors, targets, scale_factor);
    }

    pub fn clear_window(&self, hwnd: isize) {
        self.handle.clear_window(hwnd);
    }

    pub fn clear_all(&self) {
        self.handle.clear_all();
    }

    /// Consumes whether stylus input occurred since the last poll (keeps Vault auto-lock alive).
    pub fn take_activity(&self) -> bool {
        self.handle
            .inner
            .activity_flag
            .swap(false, Ordering::AcqRel)
    }

    /// Returns `true` once any `PT_PEN` pointer has interacted with a remote canvas in this app run.
    pub fn stylus_detected(&self) -> bool {
        self.handle.inner.stylus_detected.load(Ordering::Acquire)
    }
}

impl Drop for PenInputManager {
    fn drop(&mut self) {
        self.handle.clear_all();
    }
}

impl PenInputHandle {
    pub fn sync_window(
        &self,
        hwnd: isize,
        session: Option<Arc<DesktopSession>>,
        allowed_monitors: &[u32],
        targets: &[PenCanvasTarget],
        scale_factor: f32,
    ) {
        #[cfg(target_os = "windows")]
        {
            win32_impl::sync_window(
                &self.inner,
                hwnd,
                session,
                allowed_monitors,
                targets,
                scale_factor,
            );
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (hwnd, session, allowed_monitors, targets, scale_factor);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn update_target_bounds(
        &self,
        hwnd: isize,
        monitor_index: u32,
        bounds: Bounds<Pixels>,
        clip_bounds: Option<Bounds<Pixels>>,
        exclude_rects: [Option<(f32, f32, f32, f32)>; 5],
        remote_w: u32,
        remote_h: u32,
        scale_factor: f32,
    ) {
        #[cfg(target_os = "windows")]
        {
            win32_impl::update_target_bounds(
                &self.inner,
                hwnd,
                monitor_index,
                bounds,
                clip_bounds,
                exclude_rects,
                remote_w,
                remote_h,
                scale_factor,
            );
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (
                hwnd,
                monitor_index,
                bounds,
                clip_bounds,
                exclude_rects,
                remote_w,
                remote_h,
                scale_factor,
            );
        }
    }

    pub fn clear_window(&self, hwnd: isize) {
        #[cfg(target_os = "windows")]
        {
            win32_impl::clear_window(&self.inner, hwnd);
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = hwnd;
        }
    }

    pub fn clear_all(&self) {
        #[cfg(target_os = "windows")]
        {
            win32_impl::clear_all(&self.inner);
        }
    }
}

#[cfg(target_os = "windows")]
mod win32_impl {
    use super::*;
    use std::ffi::c_void;
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
    use windows::Win32::Graphics::Gdi::ScreenToClient;
    use windows::Win32::UI::HiDpi::GetDpiForWindow;
    use windows::Win32::UI::Input::Pointer::{
        GetPointerPenInfo, GetPointerPenInfoHistory, GetPointerType, POINTER_PEN_INFO,
    };
    use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
    use windows::Win32::UI::WindowsAndMessaging::{
        POINTER_INPUT_TYPE, PT_PEN, WA_INACTIVE, WM_ACTIVATE, WM_CANCELMODE, WM_KILLFOCUS,
        WM_NCDESTROY, WM_POINTERCAPTURECHANGED, WM_POINTERDOWN, WM_POINTERENTER, WM_POINTERLEAVE,
        WM_POINTERUP, WM_POINTERUPDATE,
    };

    const PEN_INPUT_SUBCLASS_ID: usize = 0x5658_504E; // "VXPN"

    struct SubclassRefData {
        state: Arc<PenWindowState>,
        inner: std::sync::Weak<PenInputInner>,
    }

    fn effective_scale(hwnd: HWND, stored_scale: f32) -> f32 {
        if stored_scale.is_finite() && stored_scale > 0.1 {
            stored_scale
        } else {
            let dpi = unsafe { GetDpiForWindow(hwnd) };
            if dpi > 0 { dpi as f32 / 96.0 } else { 1.0 }
        }
    }

    fn screen_pt_to_logical(hwnd: HWND, screen_pt: POINT, scale: f32) -> Option<(f32, f32)> {
        let mut pt = screen_pt;
        if !unsafe { ScreenToClient(hwnd, &mut pt) }.as_bool() {
            return None;
        }
        Some((pt.x as f32 / scale, pt.y as f32 / scale))
    }

    fn read_pen_samples(msg: u32, pointer_id: u32) -> Vec<POINTER_PEN_INFO> {
        if msg == WM_POINTERUPDATE {
            let mut count = 0u32;
            if unsafe { GetPointerPenInfoHistory(pointer_id, &mut count, None) }.is_ok()
                && count > 0
            {
                let capped = (count as usize).min(MAX_PEN_HISTORY);
                let mut buf = vec![POINTER_PEN_INFO::default(); capped];
                let mut fetch_count = capped as u32;
                if unsafe {
                    GetPointerPenInfoHistory(pointer_id, &mut fetch_count, Some(buf.as_mut_ptr()))
                }
                .is_ok()
                    && fetch_count > 0
                {
                    buf.truncate((fetch_count as usize).min(capped));
                    // `GetPointerPenInfoHistory` returns newest at [0]; reverse for chronological order.
                    buf.reverse();
                    return buf;
                }
            }
        }
        let mut single = POINTER_PEN_INFO::default();
        if unsafe { GetPointerPenInfo(pointer_id, &mut single) }.is_ok() {
            vec![single]
        } else {
            Vec::new()
        }
    }

    /// Processes a `PT_PEN` message for `state`. Returns `true` when the message was consumed
    /// (targeted a remote canvas or an active remote contact stroke) and should return `LRESULT(0)`.
    fn handle_pen_message(
        hwnd: HWND,
        msg: u32,
        pointer_id: u32,
        state: &PenWindowState,
    ) -> bool {
        if msg == WM_POINTERCAPTURECHANGED {
            if let Ok(mut st) = state.mutable.try_lock() {
                let matches_active = st
                    .active_contact
                    .is_some_and(|(pid, _, _, _)| pid == pointer_id);
                let matches_hover = st
                    .hovered_pointer
                    .is_some_and(|(pid, _, _, _)| pid == pointer_id);
                if matches_active || matches_hover {
                    state.cancel_active_or_hover_locked(&mut st);
                    return true;
                }
            }
            return false;
        }

        let samples = read_pen_samples(msg, pointer_id);
        if samples.is_empty() {
            // If `WM_POINTERLEAVE` arrived after Windows already tore down pointer info, still
            // cancel any tracked active/hovered state for this pointer ID.
            if msg == WM_POINTERLEAVE
                && let Ok(mut st) = state.mutable.try_lock()
            {
                if st
                    .active_contact
                    .is_some_and(|(pid, _, _, _)| pid == pointer_id)
                {
                    if let Some((_, mon, x, y)) = st.active_contact.take() {
                        let _ = state.dispatch_tx.send(PenDispatch::Cancel {
                            hwnd: state.hwnd_raw,
                            monitor_index: mon,
                            x,
                            y,
                        });
                    }
                    st.hovered_pointer = None;
                    return true;
                }
                if st
                    .hovered_pointer
                    .is_some_and(|(pid, _, _, _)| pid == pointer_id)
                    && let Some((_, mon, x, y)) = st.hovered_pointer.take()
                {
                    let _ = state.dispatch_tx.send(PenDispatch::Event {
                        hwnd: state.hwnd_raw,
                        event: NativePenEvent {
                            monitor_index: mon,
                            x,
                            y,
                            phase: PenPhase::HoverLeave,
                            pen_flags: 0,
                            pressure: 0,
                            tilt_x: 0,
                            tilt_y: 0,
                            rotation: 0,
                        },
                    });
                    return true;
                }
            }
            return false;
        }

        let Ok(mut st) = state.mutable.try_lock() else {
            return false;
        };
        if st.targets.is_empty() {
            return false;
        }
        let scale = effective_scale(hwnd, st.scale_factor);
        let mut consumed = false;

        for sample in samples {
            let pflags = sample.pointerInfo.pointerFlags.0;
            let Some(mut phase) = classify_pen_phase(msg, pflags) else {
                continue;
            };
            let Some((lx, ly)) =
                screen_pt_to_logical(hwnd, sample.pointerInfo.ptPixelLocation, scale)
            else {
                continue;
            };

            let active_mon = st
                .active_contact
                .and_then(|(pid, mon, _, _)| (pid == pointer_id).then_some(mon));

            if phase == PenPhase::Cancel {
                if let Some((_, mon, last_x, last_y)) = st.active_contact.take() {
                    let (cx, cy) = hit_test_pen_targets(lx, ly, &st.targets, Some(mon))
                        .map(|(_, x, y)| (x, y))
                        .unwrap_or((last_x, last_y));
                    let _ = state.dispatch_tx.send(PenDispatch::Cancel {
                        hwnd: state.hwnd_raw,
                        monitor_index: mon,
                        x: cx,
                        y: cy,
                    });
                    st.hovered_pointer = None;
                    consumed = true;
                } else if let Some((_, mon, last_x, last_y)) = st.hovered_pointer.take() {
                    let _ = state.dispatch_tx.send(PenDispatch::Event {
                        hwnd: state.hwnd_raw,
                        event: NativePenEvent {
                            monitor_index: mon,
                            x: last_x,
                            y: last_y,
                            phase: PenPhase::HoverLeave,
                            pen_flags: 0,
                            pressure: 0,
                            tilt_x: 0,
                            tilt_y: 0,
                            rotation: 0,
                        },
                    });
                    consumed = true;
                }
                continue;
            }

            if phase == PenPhase::HoverLeave {
                if active_mon.is_some()
                    && let Some((_, mon, last_x, last_y)) = st.active_contact.take()
                {
                    let _ = state.dispatch_tx.send(PenDispatch::Cancel {
                        hwnd: state.hwnd_raw,
                        monitor_index: mon,
                        x: last_x,
                        y: last_y,
                    });
                    st.hovered_pointer = None;
                    consumed = true;
                } else if st
                    .hovered_pointer
                    .is_some_and(|(pid, _, _, _)| pid == pointer_id)
                    && let Some((_, mon, last_x, last_y)) = st.hovered_pointer.take()
                {
                    let _ = state.dispatch_tx.send(PenDispatch::Event {
                        hwnd: state.hwnd_raw,
                        event: NativePenEvent {
                            monitor_index: mon,
                            x: last_x,
                            y: last_y,
                            phase: PenPhase::HoverLeave,
                            pen_flags: 0,
                            pressure: 0,
                            tilt_x: 0,
                            tilt_y: 0,
                            rotation: 0,
                        },
                    });
                    consumed = true;
                }
                continue;
            }

            let Some((mon, rx, ry)) = hit_test_pen_targets(lx, ly, &st.targets, active_mon) else {
                // Pointer is hovering/tapping outside remote canvases (e.g., TopBar or Sidebar).
                // Emit HoverLeave if we were previously hovering a canvas, then let GPUI handle it!
                if st
                    .hovered_pointer
                    .is_some_and(|(pid, _, _, _)| pid == pointer_id)
                    && let Some((_, prev_mon, last_x, last_y)) = st.hovered_pointer.take()
                {
                    let _ = state.dispatch_tx.send(PenDispatch::Event {
                        hwnd: state.hwnd_raw,
                        event: NativePenEvent {
                            monitor_index: prev_mon,
                            x: last_x,
                            y: last_y,
                            phase: PenPhase::HoverLeave,
                            pen_flags: 0,
                            pressure: 0,
                            tilt_x: 0,
                            tilt_y: 0,
                            rotation: 0,
                        },
                    });
                }
                continue;
            };

            // If hovering transitioned directly from one Side-by-Side canvas to another, emit a
            // clean HoverLeave on the prior display first.
            if active_mon.is_none()
                && let Some((hpid, prev_mon, prev_x, prev_y)) = st.hovered_pointer
                && hpid == pointer_id
                && prev_mon != mon
            {
                let _ = state.dispatch_tx.send(PenDispatch::Event {
                    hwnd: state.hwnd_raw,
                    event: NativePenEvent {
                        monitor_index: prev_mon,
                        x: prev_x,
                        y: prev_y,
                        phase: PenPhase::HoverLeave,
                        pen_flags: 0,
                        pressure: 0,
                        tilt_x: 0,
                        tilt_y: 0,
                        rotation: 0,
                    },
                });
                st.hovered_pointer = None;
                if phase == PenPhase::HoverMove {
                    phase = PenPhase::HoverEnter;
                }
            }

            // If we receive `Up` for a pointer we never saw `Down` on (e.g., stroke started over
            // TopBar chrome and dragged down into the canvas), do NOT swallow it so GPUI completes
            // its own button release cleanly.
            if phase == PenPhase::Up && active_mon.is_none() {
                continue;
            }
            // Likewise, if a `Move` arrives while `active_mon.is_none()` (contact started outside
            // canvas), ignore it and pass through to GPUI.
            if phase == PenPhase::Move && active_mon.is_none() {
                continue;
            }

            let wire_flags = win32_pen_flags_to_wire(sample.penFlags);
            let (pressure, tilt_x, tilt_y, rotation) = extract_pen_metrics(
                phase,
                sample.penMask,
                sample.pressure,
                sample.tiltX,
                sample.tiltY,
                sample.rotation,
            );
            let ev = NativePenEvent {
                monitor_index: mon,
                x: rx,
                y: ry,
                phase,
                pen_flags: wire_flags,
                pressure,
                tilt_x,
                tilt_y,
                rotation,
            };

            match phase {
                PenPhase::Down => {
                    if let Some((old_pid, old_mon, old_x, old_y)) = st.active_contact.take()
                        && old_pid != pointer_id
                    {
                        let _ = state.dispatch_tx.send(PenDispatch::Cancel {
                            hwnd: state.hwnd_raw,
                            monitor_index: old_mon,
                            x: old_x,
                            y: old_y,
                        });
                    }
                    st.hovered_pointer = None;
                    st.active_contact = Some((pointer_id, mon, rx, ry));
                }
                PenPhase::Move => {
                    st.active_contact = Some((pointer_id, mon, rx, ry));
                }
                PenPhase::Up => {
                    st.active_contact = None;
                    let still_inside = st
                        .targets
                        .iter()
                        .find(|t| t.monitor_index == mon)
                        .is_some_and(|t| t.contains(lx, ly));
                    if still_inside {
                        st.hovered_pointer = Some((pointer_id, mon, rx, ry));
                    } else {
                        st.hovered_pointer = None;
                    }
                }
                PenPhase::HoverEnter | PenPhase::HoverMove => {
                    st.hovered_pointer = Some((pointer_id, mon, rx, ry));
                }
                PenPhase::HoverLeave | PenPhase::Cancel => {}
            }

            state.stylus_detected.store(true, Ordering::Release);
            state.activity_flag.store(true, Ordering::Relaxed);
            let _ = state.dispatch_tx.send(PenDispatch::Event {
                hwnd: state.hwnd_raw,
                event: ev,
            });
            consumed = true;
        }

        consumed
    }

    unsafe extern "system" fn pen_input_subclass_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        _uid_subclass: usize,
        dw_ref_data: usize,
    ) -> LRESULT {
        if dw_ref_data != 0 {
            // SAFETY: `dw_ref_data` owns a `Box<SubclassRefData>` until `RemoveWindowSubclass`
            // executes in `WM_NCDESTROY` below.
            let ref_data = unsafe { &*(dw_ref_data as *const SubclassRefData) };
            let state = &ref_data.state;
            match msg {
                WM_POINTERENTER
                | WM_POINTERLEAVE
                | WM_POINTERDOWN
                | WM_POINTERUPDATE
                | WM_POINTERUP
                | WM_POINTERCAPTURECHANGED => {
                    if state.enabled.load(Ordering::Acquire) {
                        let pointer_id = (wparam.0 & 0xFFFF) as u32;
                        let mut ptype = POINTER_INPUT_TYPE::default();
                        match unsafe { GetPointerType(pointer_id, &mut ptype) } {
                            Ok(()) if ptype == PT_PEN => {
                                if handle_pen_message(hwnd, msg, pointer_id, state) {
                                    return LRESULT(0);
                                }
                            }
                            Ok(()) => {
                                // Explicitly non-pen pointer (mouse / touch / touchpad): never touch pen state.
                            }
                            Err(_) if matches!(msg, WM_POINTERLEAVE | WM_POINTERCAPTURECHANGED) => {
                                // Pointer handle already torn down by Windows: unwind any tracked
                                // pen state for this pointer ID, then let `DefSubclassProc` run.
                                let _ = handle_pen_message(hwnd, msg, pointer_id, state);
                            }
                            Err(_) => {}
                        }
                    }
                }
                WM_KILLFOCUS | WM_CANCELMODE => {
                    if let Ok(mut st) = state.mutable.try_lock() {
                        state.cancel_active_or_hover_locked(&mut st);
                    }
                }
                WM_ACTIVATE => {
                    if ((wparam.0 & 0xFFFF) as u32) == WA_INACTIVE
                        && let Ok(mut st) = state.mutable.try_lock()
                    {
                        state.cancel_active_or_hover_locked(&mut st);
                    }
                }
                WM_NCDESTROY => {
                    state.enabled.store(false, Ordering::Release);
                    if let Ok(mut st) = state.mutable.try_lock() {
                        state.cancel_active_or_hover_locked(&mut st);
                        st.targets.clear();
                        st.bound_session_id = None;
                    }
                    let _ = state.dispatch_tx.send(PenDispatch::UnbindSession {
                        hwnd: state.hwnd_raw,
                    });
                    if let Some(inner) = ref_data.inner.upgrade()
                        && let Ok(mut guard) = inner.windows.lock()
                    {
                        guard.remove(&state.hwnd_raw);
                    }
                    // Remove subclass BEFORE `DefSubclassProc` so ComCtl32 can never re-enter
                    // during teardown prior to reclaiming `Box<SubclassRefData>`.
                    unsafe {
                        let _ = RemoveWindowSubclass(
                            hwnd,
                            Some(pen_input_subclass_proc),
                            PEN_INPUT_SUBCLASS_ID,
                        );
                    }
                    let res = unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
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
        inner: &Arc<PenInputInner>,
        hwnd_raw: isize,
    ) -> Result<Arc<PenWindowState>, String> {
        let mut guard = inner
            .windows
            .lock()
            .map_err(|_| "Pen input lock poisoned".to_string())?;
        if let Some(existing) = guard.get(&hwnd_raw) {
            return Ok(existing.clone());
        }
        let state = Arc::new(PenWindowState::new(
            hwnd_raw,
            inner.activity_flag.clone(),
            inner.stylus_detected.clone(),
            inner.dispatch_tx.clone(),
        ));
        let ref_data = Box::new(SubclassRefData {
            state: state.clone(),
            inner: Arc::downgrade(inner),
        });
        let ref_ptr = Box::into_raw(ref_data);
        let ok = unsafe {
            SetWindowSubclass(
                HWND(hwnd_raw as *mut c_void),
                Some(pen_input_subclass_proc),
                PEN_INPUT_SUBCLASS_ID,
                ref_ptr as usize,
            )
        };
        if !ok.as_bool() {
            unsafe {
                drop(Box::from_raw(ref_ptr));
            }
            return Err("Failed installing Win32 WM_POINTER subclass for pen input.".into());
        }
        guard.insert(hwnd_raw, state.clone());
        Ok(state)
    }

    pub fn sync_window(
        inner: &Arc<PenInputInner>,
        hwnd_raw: isize,
        session: Option<Arc<DesktopSession>>,
        allowed_monitors: &[u32],
        targets: &[PenCanvasTarget],
        scale_factor: f32,
    ) {
        if hwnd_raw == 0 {
            return;
        }
        let Some(sess) = session.filter(|_| !allowed_monitors.is_empty()) else {
            clear_window(inner, hwnd_raw);
            return;
        };
        let Ok(state) = ensure_window_state(inner, hwnd_raw) else {
            return;
        };
        if let Ok(mut st) = state.mutable.lock() {
            let sess_changed = st.bound_session_id.as_deref() != Some(sess.id.as_str());
            if sess_changed {
                state.cancel_active_or_hover_locked(&mut st);
                st.bound_session_id = Some(sess.id.clone());
                let _ = inner.dispatch_tx.send(PenDispatch::BindSession {
                    hwnd: hwnd_raw,
                    session: sess,
                });
            }
            if st.allowed_monitors.as_slice() != allowed_monitors {
                st.allowed_monitors.clear();
                st.allowed_monitors.extend_from_slice(allowed_monitors);
            }
            // If an active contact monitor disappeared from allowed monitors, unwind it cleanly.
            if let Some((_, active_mon, _, _)) = st.active_contact
                && !allowed_monitors.contains(&active_mon)
            {
                state.cancel_active_or_hover_locked(&mut st);
            }
            st.targets
                .retain(|t| allowed_monitors.contains(&t.monitor_index));
            for &t in targets {
                if !allowed_monitors.contains(&t.monitor_index) {
                    continue;
                }
                if let Some(existing) = st
                    .targets
                    .iter_mut()
                    .find(|x| x.monitor_index == t.monitor_index)
                {
                    *existing = t;
                } else {
                    st.targets.push(t);
                }
            }
            st.scale_factor = if scale_factor.is_finite() && scale_factor > 0.1 {
                scale_factor
            } else {
                1.0
            };
        }
        state.enabled.store(true, Ordering::Release);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn update_target_bounds(
        inner: &Arc<PenInputInner>,
        hwnd_raw: isize,
        monitor_index: u32,
        bounds: Bounds<Pixels>,
        clip_bounds: Option<Bounds<Pixels>>,
        exclude_rects: [Option<(f32, f32, f32, f32)>; 5],
        remote_w: u32,
        remote_h: u32,
        scale_factor: f32,
    ) {
        if hwnd_raw == 0 {
            return;
        }
        let state = inner
            .windows
            .lock()
            .ok()
            .and_then(|g| g.get(&hwnd_raw).cloned());
        let Some(state) = state else {
            return;
        };
        if !state.enabled.load(Ordering::Acquire) {
            return;
        }
        let next_target = PenCanvasTarget::from_gpui_bounds_clipped(
            monitor_index,
            bounds,
            clip_bounds,
            exclude_rects,
            remote_w,
            remote_h,
        );
        if let Ok(mut st) = state.mutable.try_lock() {
            if !st.allowed_monitors.contains(&monitor_index) {
                return;
            }
            match next_target {
                Some(target) => {
                    if let Some(existing) = st
                        .targets
                        .iter_mut()
                        .find(|t| t.monitor_index == monitor_index)
                    {
                        if *existing != target {
                            *existing = target;
                        }
                    } else {
                        st.targets.push(target);
                    }
                }
                None => {
                    st.targets.retain(|t| t.monitor_index != monitor_index);
                }
            }
            if scale_factor.is_finite() && scale_factor > 0.1 {
                st.scale_factor = scale_factor;
            }
        }
    }

    pub fn clear_window(inner: &Arc<PenInputInner>, hwnd_raw: isize) {
        if hwnd_raw == 0 {
            return;
        }
        let state = inner
            .windows
            .lock()
            .ok()
            .and_then(|g| g.get(&hwnd_raw).cloned());
        let Some(state) = state else {
            return;
        };
        state.enabled.store(false, Ordering::Release);
        if let Ok(mut st) = state.mutable.lock() {
            let was_bound = st.bound_session_id.take().is_some();
            state.cancel_active_or_hover_locked(&mut st);
            st.allowed_monitors.clear();
            st.targets.clear();
            if was_bound {
                let _ = inner
                    .dispatch_tx
                    .send(PenDispatch::UnbindSession { hwnd: hwnd_raw });
            }
        }
    }

    pub fn clear_all(inner: &Arc<PenInputInner>) {
        let states: Vec<Arc<PenWindowState>> = inner
            .windows
            .lock()
            .map(|g| g.values().cloned().collect())
            .unwrap_or_default();
        for state in states {
            state.enabled.store(false, Ordering::Release);
            if let Ok(mut st) = state.mutable.lock() {
                let was_bound = st.bound_session_id.take().is_some();
                state.cancel_active_or_hover_locked(&mut st);
                st.allowed_monitors.clear();
                st.targets.clear();
                if was_bound {
                    let _ = inner.dispatch_tx.send(PenDispatch::UnbindSession {
                        hwnd: state.hwnd_raw,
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
    fn pen_hit_test_respects_chrome_exclusion_and_active_contact_clamping() {
        let targets = [
            PenCanvasTarget {
                monitor_index: 0,
                origin_x: 100.0,
                origin_y: 80.0,
                width: 800.0,
                height: 450.0,
                clip_min_x: 100.0,
                clip_min_y: 80.0,
                clip_max_x: 900.0,
                clip_max_y: 530.0,
                exclude_rects: [None; 5],
                remote_w: 1920,
                remote_h: 1080,
            },
            PenCanvasTarget {
                monitor_index: 1,
                origin_x: 920.0,
                origin_y: 80.0,
                width: 800.0,
                height: 450.0,
                clip_min_x: 920.0,
                clip_min_y: 80.0,
                clip_max_x: 1720.0,
                clip_max_y: 530.0,
                exclude_rects: [None; 5],
                remote_w: 2560,
                remote_h: 1440,
            },
        ];

        // Hover/tap in TopBar chrome (y=20) returns None so GPUI buttons work natively.
        assert_eq!(hit_test_pen_targets(300.0, 20.0, &targets, None), None);
        // Hover/tap in gap between Side-by-Side displays returns None.
        assert_eq!(hit_test_pen_targets(910.0, 200.0, &targets, None), None);
        // Center of monitor 0 maps accurately to ~960x540.
        let hit0 = hit_test_pen_targets(500.0, 305.0, &targets, None).unwrap();
        assert_eq!(hit0.0, 0);
        assert!((hit0.1 - 960).abs() <= 1);
        assert!((hit0.2 - 540).abs() <= 1);
        // Center of monitor 1 maps accurately to ~1280x720.
        let hit1 = hit_test_pen_targets(1320.0, 305.0, &targets, None).unwrap();
        assert_eq!(hit1.0, 1);
        assert!((hit1.1 - 1280).abs() <= 1);
        assert!((hit1.2 - 720).abs() <= 1);

        // During an active contact stroke on monitor 0, dragging outside into TopBar/monitor 1
        // clamps cleanly to monitor 0's edge instead of dropping or jumping monitors.
        assert_eq!(
            hit_test_pen_targets(1400.0, 10.0, &targets, Some(0)),
            Some((0, 1919, 0))
        );
        assert_eq!(
            hit_test_pen_targets(-50.0, 900.0, &targets, Some(0)),
            Some((0, 0, 1079))
        );
        // NaN/Inf inputs are rejected safely.
        assert_eq!(hit_test_pen_targets(f32::NAN, 200.0, &targets, None), None);
    }

    #[test]
    fn pen_flags_metrics_and_phase_classification() {
        assert_eq!(win32_pen_flags_to_wire(0), 0);
        assert_eq!(
            win32_pen_flags_to_wire(
                WIN32_PEN_FLAG_BARREL | WIN32_PEN_FLAG_INVERTED | WIN32_PEN_FLAG_ERASER | 0xFF00
            ),
            PEN_FLAG_BARREL | PEN_FLAG_INVERTED | PEN_FLAG_ERASER
        );

        // Explicit pressure/tilt/rotation clamped properly.
        assert_eq!(
            extract_pen_metrics(
                PenPhase::Move,
                WIN32_PEN_MASK_PRESSURE
                    | WIN32_PEN_MASK_TILT_X
                    | WIN32_PEN_MASK_TILT_Y
                    | WIN32_PEN_MASK_ROTATION,
                1500,
                -120,
                95,
                405,
            ),
            (PEN_PRESSURE_MAX, -PEN_TILT_MAX, PEN_TILT_MAX, 45)
        );
        // Passive stylus missing pressure mask gets 512 in-contact, 0 on hover.
        assert_eq!(
            extract_pen_metrics(PenPhase::Down, 0, 0, 10, -10, 90),
            (DEFAULT_PASSIVE_PEN_PRESSURE, 0, 0, 0)
        );
        assert_eq!(
            extract_pen_metrics(PenPhase::HoverMove, 0, 999, 10, -10, 90),
            (0, 0, 0, 0)
        );

        assert_eq!(
            classify_pen_phase(WIN32_WM_POINTERENTER, 0),
            Some(PenPhase::HoverEnter)
        );
        assert_eq!(
            classify_pen_phase(WIN32_WM_POINTERUPDATE, 0),
            Some(PenPhase::HoverMove)
        );
        assert_eq!(
            classify_pen_phase(WIN32_WM_POINTERUPDATE, WIN32_POINTER_FLAG_INCONTACT),
            Some(PenPhase::Move)
        );
        assert_eq!(
            classify_pen_phase(WIN32_WM_POINTERDOWN, WIN32_POINTER_FLAG_INCONTACT),
            Some(PenPhase::Down)
        );
        assert_eq!(classify_pen_phase(WIN32_WM_POINTERUP, 0), Some(PenPhase::Up));
        assert_eq!(
            classify_pen_phase(WIN32_WM_POINTERUPDATE, WIN32_POINTER_FLAG_CANCELED),
            Some(PenPhase::Cancel)
        );
    }

    #[test]
    fn pen_clipped_1to1_canvas_excludes_topbar_sidebar_and_pill_while_mapping_scrolled_coords() {
        use gpui::{point, px, size};
        // 1920x1080 canvas in 1:1 mode scrolled by (-200, -100), visibly clipped to stage
        // [0..800, 40..640], with a top-center fullscreen pill exclusion [280..520, 40..92].
        let canvas_bounds = Bounds::new(point(px(-200.0), px(-100.0)), size(px(1920.0), px(1080.0)));
        let stage_clip = Bounds::new(point(px(0.0), px(40.0)), size(px(800.0), px(600.0)));
        let target = PenCanvasTarget::from_gpui_bounds_clipped(
            0,
            canvas_bounds,
            Some(stage_clip),
            [
                Some((280.0, 40.0, 520.0, 92.0)),
                Some((200.0, 560.0, 600.0, 640.0)),
                Some((466.0, 266.0, 786.0, 626.0)),
                None,
                Some((12.0, 364.0, 788.0, 628.0)),
            ],
            1920,
            1080,
        )
        .expect("visible clipped target");

        // TopBar tap (y = 20) & Sidebar tap (x = 950) lie inside raw canvas bounds but outside
        // visible stage clip -> must return None so GPUI receives the stylus click natively!
        assert_eq!(hit_test_pen_targets(300.0, 20.0, &[target], None), None);
        assert_eq!(hit_test_pen_targets(950.0, 250.0, &[target], None), None);
        // Fullscreen pill, bottom HUD, Support Chat drawer & bottom Remote Shell drawer -> excluded.
        assert_eq!(hit_test_pen_targets(400.0, 60.0, &[target], None), None);
        assert_eq!(hit_test_pen_targets(400.0, 600.0, &[target], None), None);
        assert_eq!(hit_test_pen_targets(620.0, 400.0, &[target], None), None);
        assert_eq!(hit_test_pen_targets(120.0, 500.0, &[target], None), None);
        // Visible canvas tap at (200, 140) maps against unclipped origin (-200, -100) -> ~(400, 240).
        let (mon, rx, ry) = hit_test_pen_targets(200.0, 140.0, &[target], None).expect("visible hit");
        assert_eq!(mon, 0);
        assert!((rx - 400).abs() <= 1);
        assert!((ry - 240).abs() <= 1);
    }
}
