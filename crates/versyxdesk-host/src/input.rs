use crate::desktop_switch::{InputDesktopTracker, send_sas_ctrl_alt_del};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc as std_mpsc;
use std::time::{Duration, Instant};
use versyxdesk_core::desktop::direct_rdp::keysym_to_rdp_scancode;
use versyxdesk_core::desktop::native_proto::{
    MAX_TOUCH_CONTACTS_PER_EVENT, NativePenEvent, NativePinchGestureEvent, PEN_FLAG_BARREL,
    PEN_FLAG_ERASER, PEN_FLAG_INVERTED, PEN_PRESSURE_MAX, PEN_ROTATION_MAX, PEN_TILT_MAX,
    PenPhase, PinchPhase, PinchWheelAccumulator, TOUCH_PRESSURE_MAX, TouchEventPayload, TouchPhase,
};
use versyxdesk_core::types::MonitorInfo;

#[cfg(target_os = "windows")]
use windows::Win32::Foundation::{POINT, RECT};
#[cfg(target_os = "windows")]
use windows::Win32::UI::Controls::{
    CreateSyntheticPointerDevice, DestroySyntheticPointerDevice, HSYNTHETICPOINTERDEVICE,
    POINTER_FEEDBACK_DEFAULT, POINTER_FEEDBACK_NONE, POINTER_TYPE_INFO, POINTER_TYPE_INFO_0,
};
#[cfg(target_os = "windows")]
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
#[cfg(target_os = "windows")]
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, GetKeyboardLayout, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT,
    KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE, KEYEVENTF_UNICODE,
    MAPVK_VK_TO_CHAR, MAPVK_VK_TO_VSC_EX, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL,
    MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP,
    MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK,
    MOUSEEVENTF_WHEEL, MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, MOUSEINPUT, MapVirtualKeyExW, SendInput,
    VIRTUAL_KEY, VK_CAPITAL, VkKeyScanExW,
};
#[cfg(target_os = "windows")]
use windows::Win32::UI::Input::Pointer::{
    InjectSyntheticPointerInput, POINTER_FLAG_CANCELED, POINTER_FLAG_CONFIDENCE, POINTER_FLAG_DOWN,
    POINTER_FLAG_INCONTACT, POINTER_FLAG_INRANGE, POINTER_FLAG_PRIMARY, POINTER_FLAG_UP,
    POINTER_FLAG_UPDATE, POINTER_FLAGS, POINTER_INFO, POINTER_PEN_INFO, POINTER_TOUCH_INFO,
};
#[cfg(target_os = "windows")]
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetSystemMetrics, GetWindowThreadProcessId, MSG, PM_REMOVE,
    PEN_FLAG_BARREL as WIN_PEN_FLAG_BARREL, PEN_FLAG_ERASER as WIN_PEN_FLAG_ERASER,
    PEN_FLAG_INVERTED as WIN_PEN_FLAG_INVERTED, PEN_MASK_PRESSURE, PEN_MASK_ROTATION,
    PEN_MASK_TILT_X, PEN_MASK_TILT_Y, PT_PEN, PT_TOUCH, PeekMessageW, SM_CXVIRTUALSCREEN,
    SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, TOUCH_MASK_CONTACTAREA,
    TOUCH_MASK_PRESSURE, XBUTTON1, XBUTTON2,
};

const MAX_ACTIVE_KEYS: usize = 64;

/// Pure-Rust representation of atomic mouse actions produced by `build_relative_mouse_actions`
/// and `build_release_button_actions` so relative movement, 5-button edges (L/M/R/X1/X2), and
/// wheel dispatch can be exhaustively unit-tested without calling live `SendInput`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RelativeMouseAction {
    Move { dx: i32, dy: i32 },
    LeftDown,
    LeftUp,
    MiddleDown,
    MiddleUp,
    RightDown,
    RightUp,
    X1Down,
    X1Up,
    X2Down,
    X2Up,
    WheelY(i16),
    WheelX(i16),
}

pub(crate) fn build_relative_mouse_actions(
    prev_buttons: u8,
    dx: i32,
    dy: i32,
    button_mask: u8,
    wheel_delta_y: i16,
    wheel_delta_x: i16,
) -> (Vec<RelativeMouseAction>, u8) {
    use versyxdesk_core::desktop::native_proto::{
        RELATIVE_MOUSE_BUTTON_MASK, RELATIVE_MOUSE_DELTA_MAX,
    };

    let clamped_dx = dx.clamp(-RELATIVE_MOUSE_DELTA_MAX, RELATIVE_MOUSE_DELTA_MAX);
    let clamped_dy = dy.clamp(-RELATIVE_MOUSE_DELTA_MAX, RELATIVE_MOUSE_DELTA_MAX);
    let next_mask = button_mask & RELATIVE_MOUSE_BUTTON_MASK;
    let prev_clean = prev_buttons & RELATIVE_MOUSE_BUTTON_MASK;
    let changed = prev_clean ^ next_mask;

    let mut actions = Vec::with_capacity(8);
    if clamped_dx != 0 || clamped_dy != 0 {
        actions.push(RelativeMouseAction::Move {
            dx: clamped_dx,
            dy: clamped_dy,
        });
    }
    if (changed & 0x01) != 0 {
        actions.push(if (next_mask & 0x01) != 0 {
            RelativeMouseAction::LeftDown
        } else {
            RelativeMouseAction::LeftUp
        });
    }
    if (changed & 0x02) != 0 {
        actions.push(if (next_mask & 0x02) != 0 {
            RelativeMouseAction::MiddleDown
        } else {
            RelativeMouseAction::MiddleUp
        });
    }
    if (changed & 0x04) != 0 {
        actions.push(if (next_mask & 0x04) != 0 {
            RelativeMouseAction::RightDown
        } else {
            RelativeMouseAction::RightUp
        });
    }
    if (changed & 0x08) != 0 {
        actions.push(if (next_mask & 0x08) != 0 {
            RelativeMouseAction::X1Down
        } else {
            RelativeMouseAction::X1Up
        });
    }
    if (changed & 0x10) != 0 {
        actions.push(if (next_mask & 0x10) != 0 {
            RelativeMouseAction::X2Down
        } else {
            RelativeMouseAction::X2Up
        });
    }
    if wheel_delta_y != 0 {
        actions.push(RelativeMouseAction::WheelY(wheel_delta_y));
    }
    if wheel_delta_x != 0 {
        actions.push(RelativeMouseAction::WheelX(wheel_delta_x));
    }
    (actions, next_mask)
}

pub(crate) fn build_release_button_actions(held_buttons: u8) -> Vec<RelativeMouseAction> {
    let mut actions = Vec::with_capacity(5);
    if (held_buttons & 0x01) != 0 {
        actions.push(RelativeMouseAction::LeftUp);
    }
    if (held_buttons & 0x02) != 0 {
        actions.push(RelativeMouseAction::MiddleUp);
    }
    if (held_buttons & 0x04) != 0 {
        actions.push(RelativeMouseAction::RightUp);
    }
    if (held_buttons & 0x08) != 0 {
        actions.push(RelativeMouseAction::X1Up);
    }
    if (held_buttons & 0x10) != 0 {
        actions.push(RelativeMouseAction::X2Up);
    }
    actions
}

/// Pure-Rust representation of a single legal Windows Ink synthetic pen injection step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PenInjectionStep {
    /// Hover enter/move while in range (not touching).
    Hover {
        gx: i32,
        gy: i32,
        pen_flags: u8,
        tilt_x: i8,
        tilt_y: i8,
        rotation: u16,
    },
    /// Initial pen contact (`POINTER_FLAG_DOWN | INRANGE | INCONTACT`).
    Down {
        gx: i32,
        gy: i32,
        pen_flags: u8,
        pressure: u16,
        tilt_x: i8,
        tilt_y: i8,
        rotation: u16,
    },
    /// Continuing contact stroke (`POINTER_FLAG_UPDATE | INRANGE | INCONTACT`).
    Move {
        gx: i32,
        gy: i32,
        pen_flags: u8,
        pressure: u16,
        tilt_x: i8,
        tilt_y: i8,
        rotation: u16,
    },
    /// Lift tip off screen while staying in hover range (`POINTER_FLAG_UP | INRANGE`).
    Up {
        gx: i32,
        gy: i32,
        pen_flags: u8,
        tilt_x: i8,
        tilt_y: i8,
        rotation: u16,
    },
    /// Leave hover range (`POINTER_FLAG_UPDATE` with neither `INRANGE` nor `INCONTACT`).
    Leave { gx: i32, gy: i32 },
    /// Cancel active contact or hover cleanly (`UP | CANCELED` or `UPDATE | CANCELED`).
    Cancel {
        gx: i32,
        gy: i32,
        was_in_contact: bool,
    },
}

/// Pure-Rust state machine guaranteeing every emitted Windows Ink `InjectSyntheticPointerInput`
/// pen transition is strictly legal (prevents duplicate `DOWN`, orphan `UP`, or stuck contact
/// across dropped network packets or focus switches).
#[derive(Debug, Default)]
pub(crate) struct PenInjectionState {
    pub in_range: bool,
    pub in_contact: bool,
    pub last_gx: i32,
    pub last_gy: i32,
    pub last_pen_flags: u8,
    pub last_tilt_x: i8,
    pub last_tilt_y: i8,
    pub last_rotation: u16,
}

impl PenInjectionState {
    pub fn is_active(&self) -> bool {
        self.in_range || self.in_contact
    }

    pub fn transition(
        &mut self,
        gx: i32,
        gy: i32,
        ev: &NativePenEvent,
    ) -> Vec<PenInjectionStep> {
        let clean = ev.sanitized();
        let mut steps = Vec::with_capacity(2);
        match clean.phase {
            PenPhase::HoverEnter | PenPhase::HoverMove => {
                if self.in_contact {
                    steps.push(PenInjectionStep::Up {
                        gx,
                        gy,
                        pen_flags: clean.pen_flags,
                        tilt_x: clean.tilt_x,
                        tilt_y: clean.tilt_y,
                        rotation: clean.rotation,
                    });
                    self.in_contact = false;
                }
                self.in_range = true;
                steps.push(PenInjectionStep::Hover {
                    gx,
                    gy,
                    pen_flags: clean.pen_flags,
                    tilt_x: clean.tilt_x,
                    tilt_y: clean.tilt_y,
                    rotation: clean.rotation,
                });
            }
            PenPhase::Down => {
                if self.in_contact {
                    // Never emit illegal duplicate DOWN; treat as contact UPDATE instead.
                    steps.push(PenInjectionStep::Move {
                        gx,
                        gy,
                        pen_flags: clean.pen_flags,
                        pressure: clean.pressure,
                        tilt_x: clean.tilt_x,
                        tilt_y: clean.tilt_y,
                        rotation: clean.rotation,
                    });
                } else {
                    self.in_range = true;
                    self.in_contact = true;
                    steps.push(PenInjectionStep::Down {
                        gx,
                        gy,
                        pen_flags: clean.pen_flags,
                        pressure: clean.pressure,
                        tilt_x: clean.tilt_x,
                        tilt_y: clean.tilt_y,
                        rotation: clean.rotation,
                    });
                }
            }
            PenPhase::Move => {
                if !self.in_contact {
                    // Promote missed Down -> legal DOWN transition before moving.
                    self.in_range = true;
                    self.in_contact = true;
                    steps.push(PenInjectionStep::Down {
                        gx,
                        gy,
                        pen_flags: clean.pen_flags,
                        pressure: clean.pressure,
                        tilt_x: clean.tilt_x,
                        tilt_y: clean.tilt_y,
                        rotation: clean.rotation,
                    });
                } else {
                    steps.push(PenInjectionStep::Move {
                        gx,
                        gy,
                        pen_flags: clean.pen_flags,
                        pressure: clean.pressure,
                        tilt_x: clean.tilt_x,
                        tilt_y: clean.tilt_y,
                        rotation: clean.rotation,
                    });
                }
            }
            PenPhase::Up => {
                if self.in_contact {
                    self.in_contact = false;
                    self.in_range = true;
                    steps.push(PenInjectionStep::Up {
                        gx,
                        gy,
                        pen_flags: clean.pen_flags,
                        tilt_x: clean.tilt_x,
                        tilt_y: clean.tilt_y,
                        rotation: clean.rotation,
                    });
                }
            }
            PenPhase::HoverLeave => {
                if self.in_contact {
                    self.in_contact = false;
                    steps.push(PenInjectionStep::Up {
                        gx,
                        gy,
                        pen_flags: clean.pen_flags,
                        tilt_x: clean.tilt_x,
                        tilt_y: clean.tilt_y,
                        rotation: clean.rotation,
                    });
                }
                if self.in_range {
                    self.in_range = false;
                    steps.push(PenInjectionStep::Leave { gx, gy });
                }
            }
            PenPhase::Cancel => {
                if self.in_contact || self.in_range {
                    let was_in_contact = self.in_contact;
                    self.in_contact = false;
                    self.in_range = false;
                    steps.push(PenInjectionStep::Cancel {
                        gx,
                        gy,
                        was_in_contact,
                    });
                }
            }
        }
        self.last_gx = gx;
        self.last_gy = gy;
        self.last_pen_flags = clean.pen_flags;
        self.last_tilt_x = clean.tilt_x;
        self.last_tilt_y = clean.tilt_y;
        self.last_rotation = clean.rotation;
        steps
    }

    pub fn release_all_step(&mut self) -> Option<PenInjectionStep> {
        if !self.is_active() {
            return None;
        }
        let was_in_contact = self.in_contact;
        self.in_contact = false;
        self.in_range = false;
        Some(PenInjectionStep::Cancel {
            gx: self.last_gx,
            gy: self.last_gy,
            was_in_contact,
        })
    }
}

/// Pure-Rust representation of a 2-finger synthetic touch pinch step (symmetric horizontal span).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TouchPinchStep {
    Down { p1: (i32, i32), p2: (i32, i32) },
    Update { p1: (i32, i32), p2: (i32, i32) },
    Up { p1: (i32, i32), p2: (i32, i32), canceled: bool },
}

#[derive(Debug, Default)]
pub(crate) struct TouchPinchState {
    pub active: bool,
    pub center_gx: i32,
    pub center_gy: i32,
    pub half_span: f32,
    pub min_x: i32,
    pub max_x: i32,
    pub min_y: i32,
    pub max_y: i32,
}

impl TouchPinchState {
    const INITIAL_HALF_SPAN: f32 = 96.0;
    const MIN_HALF_SPAN: f32 = 24.0;

    fn clamp_center_x(gx: i32, min_x: i32, max_x: i32, width: u32) -> i32 {
        let margin = Self::INITIAL_HALF_SPAN
            .min((width as f32) * 0.25)
            .round() as i32;
        let lo = min_x.saturating_add(margin);
        let hi = max_x.saturating_sub(margin);
        if lo <= hi {
            gx.clamp(lo, hi)
        } else {
            min_x.saturating_add((width / 2) as i32).clamp(min_x, max_x)
        }
    }

    fn contact_pair(&self) -> ((i32, i32), (i32, i32)) {
        let max_left = (self.center_gx - self.min_x).max(4);
        let max_right = (self.max_x - self.center_gx).max(4);
        let max_span = max_left.min(max_right) as f32;
        let span = self
            .half_span
            .clamp(Self::MIN_HALF_SPAN.min(max_span), max_span.max(4.0))
            .round() as i32;
        let cy = self.center_gy.clamp(self.min_y, self.max_y);
        let x1 = (self.center_gx - span).clamp(self.min_x, self.max_x);
        let x2 = (self.center_gx + span).clamp(self.min_x, self.max_x);
        ((x1, cy), (x2, cy))
    }

    pub fn transition(
        &mut self,
        monitor: &MonitorInfo,
        ev: &NativePinchGestureEvent,
    ) -> Option<TouchPinchStep> {
        let clean = ev.sanitized();
        let min_x = monitor.x;
        let max_x = monitor.x.saturating_add(monitor.width.saturating_sub(1) as i32);
        let min_y = monitor.y;
        let max_y = monitor.y.saturating_add(monitor.height.saturating_sub(1) as i32);
        let raw_gx = monitor
            .x
            .saturating_add(clean.x.clamp(0, monitor.width.saturating_sub(1) as i32));
        let gx = Self::clamp_center_x(raw_gx, min_x, max_x, monitor.width);
        let gy = monitor
            .y
            .saturating_add(clean.y.clamp(0, monitor.height.saturating_sub(1) as i32));
        let max_span = ((monitor.width / 2).saturating_sub(8)).max(32) as f32;

        match clean.phase {
            PinchPhase::Start => {
                self.min_x = min_x;
                self.max_x = max_x;
                self.min_y = min_y;
                self.max_y = max_y;
                self.center_gx = gx;
                self.center_gy = gy;
                self.half_span = Self::INITIAL_HALF_SPAN.min(max_span);
                let (p1, p2) = self.contact_pair();
                if self.active {
                    Some(TouchPinchStep::Update { p1, p2 })
                } else {
                    self.active = true;
                    Some(TouchPinchStep::Down { p1, p2 })
                }
            }
            PinchPhase::Update => {
                let factor = (1.0 + (clean.scale_delta_ppm as f32) / 1_000_000.0).clamp(0.5, 1.5);
                if !self.active {
                    self.min_x = min_x;
                    self.max_x = max_x;
                    self.min_y = min_y;
                    self.max_y = max_y;
                    self.center_gx = gx;
                    self.center_gy = gy;
                    self.half_span = (Self::INITIAL_HALF_SPAN * factor).clamp(Self::MIN_HALF_SPAN, max_span);
                    self.active = true;
                    let (p1, p2) = self.contact_pair();
                    Some(TouchPinchStep::Down { p1, p2 })
                } else {
                    self.half_span = (self.half_span * factor).clamp(Self::MIN_HALF_SPAN, max_span);
                    let (p1, p2) = self.contact_pair();
                    Some(TouchPinchStep::Update { p1, p2 })
                }
            }
            PinchPhase::End | PinchPhase::Cancel => {
                if !self.active {
                    return None;
                }
                self.active = false;
                let (p1, p2) = self.contact_pair();
                Some(TouchPinchStep::Up {
                    p1,
                    p2,
                    canceled: clean.phase == PinchPhase::Cancel,
                })
            }
        }
    }

    pub fn release_all_step(&mut self) -> Option<TouchPinchStep> {
        if !self.active {
            return None;
        }
        self.active = false;
        let (p1, p2) = self.contact_pair();
        Some(TouchPinchStep::Up {
            p1,
            p2,
            canceled: true,
        })
    }
}

#[cfg(target_os = "windows")]
struct SyntheticPointerDeviceGuard(HSYNTHETICPOINTERDEVICE);

#[cfg(target_os = "windows")]
impl Drop for SyntheticPointerDeviceGuard {
    fn drop(&mut self) {
        unsafe {
            DestroySyntheticPointerDevice(self.0);
        }
    }
}

pub fn enable_per_monitor_dpi_awareness() {
    #[cfg(target_os = "windows")]
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InjectedKeyMode {
    Scancode(bool, u8),
    Unicode(char),
}

fn is_modifier_keysym(keysym: u32) -> bool {
    matches!(
        keysym,
        0xFFE1 | 0xFFE2 | 0xFFE3 | 0xFFE4 | 0xFFE9 | 0xFFEA | 0xFE03 | 0xFFEB | 0xFFEC
    )
}

#[derive(Debug, Clone)]
enum InputCommand {
    Mouse {
        monitor: MonitorInfo,
        x: i32,
        y: i32,
        button_mask: u8,
        wheel_delta_y: i16,
        wheel_delta_x: i16,
    },
    RelativeMouse {
        dx: i32,
        dy: i32,
        button_mask: u8,
        wheel_delta_y: i16,
        wheel_delta_x: i16,
    },
    Pen {
        monitor: MonitorInfo,
        event: NativePenEvent,
    },
    Pinch {
        monitor: MonitorInfo,
        event: NativePinchGestureEvent,
    },
    Touch {
        monitor: MonitorInfo,
        event: TouchEventPayload,
    },
    Key {
        keysym: u32,
        pressed: bool,
    },
    ReleaseAll,
}

/// Dedicated OS thread handle for input injection so `SetThreadDesktop` can follow `Default` <->
/// `Winlogon` (UAC / Lock Screen) switches cleanly without touching Tokio worker threads.
#[derive(Clone)]
pub struct InputThreadHandle {
    tx: std_mpsc::SyncSender<InputCommand>,
    /// Latch guaranteeing `release_all()` is NEVER dropped even if the bounded command queue is
    /// momentarily saturated by high-frequency pointer moves on disconnect or permission revoke.
    release_all_pending: Arc<AtomicBool>,
}

impl InputThreadHandle {
    pub fn spawn(allow_sas: bool) -> Self {
        let (tx, rx) = std_mpsc::sync_channel::<InputCommand>(512);
        let release_all_pending = Arc::new(AtomicBool::new(false));
        let worker_release_flag = release_all_pending.clone();
        std::thread::Builder::new()
            .name("versyxdesk-host-input".into())
            .spawn(move || {
                let mut injector = InputInjector::new();
                let mut tracker = InputDesktopTracker::new();
                let mut last_sync: Option<Instant> = None;

                while let Ok(cmd) = rx.recv() {
                    if worker_release_flag.swap(false, Ordering::AcqRel) {
                        injector.release_all();
                        if matches!(cmd, InputCommand::ReleaseAll) {
                            continue;
                        }
                    }
                    if last_sync.is_none_or(|t| t.elapsed() >= Duration::from_millis(80)) {
                        if matches!(tracker.sync_to_input_desktop(), Ok(true)) {
                            injector.reset_synthetic_pointer_devices();
                        }
                        last_sync = Some(Instant::now());
                    }
                    let on_secure_desktop = tracker.is_secure_desktop();
                    match cmd {
                        InputCommand::Mouse {
                            monitor,
                            x,
                            y,
                            button_mask,
                            wheel_delta_y,
                            wheel_delta_x,
                        } => {
                            injector.inject_mouse(
                                &monitor,
                                x,
                                y,
                                button_mask,
                                wheel_delta_y,
                                wheel_delta_x,
                            );
                        }
                        InputCommand::RelativeMouse {
                            dx,
                            dy,
                            button_mask,
                            wheel_delta_y,
                            wheel_delta_x,
                        } => {
                            injector.inject_relative_mouse(
                                dx,
                                dy,
                                button_mask,
                                wheel_delta_y,
                                wheel_delta_x,
                            );
                        }
                        InputCommand::Pen { monitor, event } => {
                            injector.inject_pen(&monitor, event, on_secure_desktop);
                        }
                        InputCommand::Pinch { monitor, event } => {
                            injector.inject_pinch(&monitor, event, on_secure_desktop);
                        }
                        InputCommand::Touch { monitor, event } => {
                            injector.inject_touch(&monitor, event, on_secure_desktop);
                        }
                        InputCommand::Key { keysym, pressed } => {
                            // Real Ctrl+Alt+Del triggers Windows SAS (`SendSAS(FALSE)`) when running as SYSTEM!
                            if allow_sas
                                && pressed
                                && keysym == 0xFFFF
                                && injector.has_ctrl()
                                && injector.has_alt()
                            {
                                injector.release_all();
                                if send_sas_ctrl_alt_del() {
                                    tracing::info!(
                                        "Dispatched Windows SAS (Ctrl+Alt+Del) via SendSAS"
                                    );
                                    continue;
                                }
                            }
                            injector.inject_key(keysym, pressed);
                        }
                        InputCommand::ReleaseAll => {
                            injector.release_all();
                        }
                    }
                    if worker_release_flag.swap(false, Ordering::AcqRel) {
                        injector.release_all();
                    }
                }
                injector.release_all();
            })
            .ok();

        Self {
            tx,
            release_all_pending,
        }
    }

    pub fn send_mouse(
        &self,
        monitor: MonitorInfo,
        x: i32,
        y: i32,
        button_mask: u8,
        wheel_delta_y: i16,
        wheel_delta_x: i16,
    ) {
        let _ = self.tx.try_send(InputCommand::Mouse {
            monitor,
            x,
            y,
            button_mask,
            wheel_delta_y,
            wheel_delta_x,
        });
    }

    pub fn send_relative_mouse(
        &self,
        dx: i32,
        dy: i32,
        button_mask: u8,
        wheel_delta_y: i16,
        wheel_delta_x: i16,
    ) {
        let _ = self.tx.try_send(InputCommand::RelativeMouse {
            dx,
            dy,
            button_mask,
            wheel_delta_y,
            wheel_delta_x,
        });
    }

    pub fn send_pen(&self, monitor: MonitorInfo, event: NativePenEvent) {
        let _ = self.tx.try_send(InputCommand::Pen { monitor, event });
    }

    pub fn send_pinch(&self, monitor: MonitorInfo, event: NativePinchGestureEvent) {
        let _ = self.tx.try_send(InputCommand::Pinch { monitor, event });
    }

    pub fn send_touch(&self, monitor: MonitorInfo, event: TouchEventPayload) {
        let _ = self.tx.try_send(InputCommand::Touch { monitor, event });
    }

    pub fn send_key(&self, keysym: u32, pressed: bool) {
        let _ = self.tx.try_send(InputCommand::Key { keysym, pressed });
    }

    pub fn release_all(&self) {
        self.release_all_pending.store(true, Ordering::Release);
        let _ = self.tx.try_send(InputCommand::ReleaseAll);
    }
}

#[derive(Default)]
pub struct InputInjector {
    held_buttons: u8,
    active_keys: HashMap<u32, InjectedKeyMode>,
    pen_state: PenInjectionState,
    pen_fallback_down: bool,
    pen_stroke_mouse_fallback: bool,
    pen_device_retry_after: Option<Instant>,
    touch_pinch_state: TouchPinchState,
    touch_pinch_fallback_latched: bool,
    touch_device_retry_after: Option<Instant>,
    multitouch_state: MultiTouchInjectionState,
    multitouch_fallback_down: bool,
    multitouch_stroke_mouse_fallback: bool,
    multitouch_device_retry_after: Option<Instant>,
    pinch_wheel_acc: PinchWheelAccumulator,
    pinch_ctrl_held: bool,
    #[cfg(target_os = "windows")]
    pen_device: Option<SyntheticPointerDeviceGuard>,
    #[cfg(target_os = "windows")]
    touch_device: Option<SyntheticPointerDeviceGuard>,
    #[cfg(target_os = "windows")]
    multitouch_device: Option<SyntheticPointerDeviceGuard>,
}

impl InputInjector {
    pub fn new() -> Self {
        Self::default()
    }

    fn has_ctrl(&self) -> bool {
        self.active_keys.contains_key(&0xFFE3) || self.active_keys.contains_key(&0xFFE4)
    }

    fn has_alt(&self) -> bool {
        self.active_keys.contains_key(&0xFFE9)
            || self.active_keys.contains_key(&0xFFEA)
            || self.active_keys.contains_key(&0xFE03)
    }

    fn has_win(&self) -> bool {
        self.active_keys.contains_key(&0xFFEB) || self.active_keys.contains_key(&0xFFEC)
    }

    fn has_shift(&self) -> bool {
        self.active_keys.contains_key(&0xFFE1) || self.active_keys.contains_key(&0xFFE2)
    }

    pub fn inject_mouse(
        &mut self,
        monitor: &MonitorInfo,
        x: i32,
        y: i32,
        button_mask: u8,
        wheel_delta_y: i16,
        wheel_delta_x: i16,
    ) {
        #[cfg(target_os = "windows")]
        {
            let (vx, vy, vw, vh) = unsafe {
                (
                    GetSystemMetrics(SM_XVIRTUALSCREEN),
                    GetSystemMetrics(SM_YVIRTUALSCREEN),
                    GetSystemMetrics(SM_CXVIRTUALSCREEN).max(1),
                    GetSystemMetrics(SM_CYVIRTUALSCREEN).max(1),
                )
            };

            let max_x = monitor.width.saturating_sub(1) as i32;
            let max_y = monitor.height.saturating_sub(1) as i32;
            let gx = monitor.x.saturating_add(x.clamp(0, max_x));
            let gy = monitor.y.saturating_add(y.clamp(0, max_y));

            // Exact pixel-center inverse of Win32 virtual desktop mapping: floor(abs * vw / 65536) == gx - vx
            let abs_x = ((((gx - vx) as i64) * 65536 + 32768) / (vw as i64)).clamp(0, 65535) as i32;
            let abs_y = ((((gy - vy) as i64) * 65536 + 32768) / (vh as i64)).clamp(0, 65535) as i32;

            let next_mask = button_mask & 0x07;
            let changed = (self.held_buttons & 0x07) ^ next_mask;
            let release_x1 = (self.held_buttons & 0x08) != 0;
            let release_x2 = (self.held_buttons & 0x10) != 0;

            let mut inputs = [INPUT::default(); 8];
            let mut count = 0usize;
            inputs[count] = make_mouse_input(
                abs_x,
                abs_y,
                0,
                MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
            );
            count += 1;

            if (changed & 0x01) != 0 {
                let flag = if (next_mask & 0x01) != 0 {
                    MOUSEEVENTF_LEFTDOWN
                } else {
                    MOUSEEVENTF_LEFTUP
                };
                inputs[count] = make_mouse_input(
                    abs_x,
                    abs_y,
                    0,
                    flag | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                );
                count += 1;
            }
            if (changed & 0x02) != 0 {
                let flag = if (next_mask & 0x02) != 0 {
                    MOUSEEVENTF_MIDDLEDOWN
                } else {
                    MOUSEEVENTF_MIDDLEUP
                };
                inputs[count] = make_mouse_input(
                    abs_x,
                    abs_y,
                    0,
                    flag | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                );
                count += 1;
            }
            if (changed & 0x04) != 0 {
                let flag = if (next_mask & 0x04) != 0 {
                    MOUSEEVENTF_RIGHTDOWN
                } else {
                    MOUSEEVENTF_RIGHTUP
                };
                inputs[count] = make_mouse_input(
                    abs_x,
                    abs_y,
                    0,
                    flag | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                );
                count += 1;
            }
            if release_x1 {
                inputs[count] = make_mouse_input(0, 0, u32::from(XBUTTON1), MOUSEEVENTF_XUP);
                count += 1;
            }
            if release_x2 {
                inputs[count] = make_mouse_input(0, 0, u32::from(XBUTTON2), MOUSEEVENTF_XUP);
                count += 1;
            }

            if wheel_delta_y != 0 {
                inputs[count] = make_mouse_input(
                    0,
                    0,
                    wheel_delta_y as i32 as u32,
                    MOUSEEVENTF_WHEEL,
                );
                count += 1;
            }
            if wheel_delta_x != 0 {
                inputs[count] = make_mouse_input(
                    0,
                    0,
                    wheel_delta_x as i32 as u32,
                    MOUSEEVENTF_HWHEEL,
                );
                count += 1;
            }

            self.held_buttons = next_mask;
            send_win32_inputs(&inputs[..count]);
        }

        #[cfg(not(target_os = "windows"))]
        {
            let _ = (monitor, x, y, button_mask, wheel_delta_y, wheel_delta_x);
        }
    }

    /// Injects pure relative mouse motion (`MOUSEEVENTF_MOVE` without `MOUSEEVENTF_ABSOLUTE` or
    /// `MOUSEEVENTF_VIRTUALDESK`), 5-button state edges (L/M/R/X1/X2), and wheel deltas atomically.
    pub fn inject_relative_mouse(
        &mut self,
        dx: i32,
        dy: i32,
        button_mask: u8,
        wheel_delta_y: i16,
        wheel_delta_x: i16,
    ) {
        let (actions, next_mask) = build_relative_mouse_actions(
            self.held_buttons,
            dx,
            dy,
            button_mask,
            wheel_delta_y,
            wheel_delta_x,
        );
        self.held_buttons = next_mask;

        #[cfg(target_os = "windows")]
        {
            if actions.is_empty() {
                return;
            }
            let mut inputs = [INPUT::default(); 8];
            let mut count = 0usize;
            for action in actions {
                if count >= inputs.len() {
                    break;
                }
                inputs[count] = relative_mouse_action_to_win32(action);
                count += 1;
            }
            send_win32_inputs(&inputs[..count]);
        }

        #[cfg(not(target_os = "windows"))]
        {
            let _ = actions;
        }
    }

    /// Destroys cached desktop-bound `HSYNTHETICPOINTERDEVICE` handles (called on `Default` <->
    /// `Winlogon` desktop transitions) after lifting any active contacts cleanly.
    pub fn reset_synthetic_pointer_devices(&mut self) {
        self.cancel_active_pen_and_pinch();
        self.pen_device_retry_after = None;
        self.touch_device_retry_after = None;
        self.multitouch_device_retry_after = None;
        #[cfg(target_os = "windows")]
        {
            self.pen_device = None;
            self.touch_device = None;
            self.multitouch_device = None;
        }
    }

    /// Pure-Rust state update when clearing `multitouch_fallback_down`: returns `true` when host
    /// `MOUSEEVENTF_LEFTUP` must be emitted because bit `0x01` was held by touch fallback.
    fn take_multitouch_fallback_left_release(&mut self) -> bool {
        if self.multitouch_fallback_down {
            self.multitouch_fallback_down = false;
            if (self.held_buttons & 0x01) != 0 {
                self.held_buttons &= !0x01;
                return true;
            }
        }
        false
    }

    fn release_multitouch_fallback_left_button(&mut self) {
        if self.take_multitouch_fallback_left_release() {
            #[cfg(target_os = "windows")]
            {
                let up = relative_mouse_action_to_win32(RelativeMouseAction::LeftUp);
                send_win32_inputs(&[up]);
            }
        }
    }

    /// Pure-Rust state update when clearing `pen_fallback_down`: returns `true` when host
    /// `MOUSEEVENTF_LEFTUP` must be emitted because bit `0x01` was held by pen fallback.
    fn take_pen_fallback_left_release(&mut self) -> bool {
        if self.pen_fallback_down {
            self.pen_fallback_down = false;
            if (self.held_buttons & 0x01) != 0 {
                self.held_buttons &= !0x01;
                return true;
            }
        }
        false
    }

    fn release_pen_fallback_left_button(&mut self) {
        if self.take_pen_fallback_left_release() {
            #[cfg(target_os = "windows")]
            {
                let up = relative_mouse_action_to_win32(RelativeMouseAction::LeftUp);
                send_win32_inputs(&[up]);
            }
        }
    }

    fn cancel_active_pen_and_pinch(&mut self) {
        if let Some(step) = self.pen_state.release_all_step() {
            #[cfg(target_os = "windows")]
            if let Some(ref dev) = self.pen_device {
                let info = pen_step_to_pointer_type_info(step);
                let _ = unsafe { InjectSyntheticPointerInput(dev.0, &[info]) };
            }
            #[cfg(not(target_os = "windows"))]
            let _ = step;
        }
        self.pen_stroke_mouse_fallback = false;
        self.release_pen_fallback_left_button();

        if let Some(step) = self.touch_pinch_state.release_all_step() {
            #[cfg(target_os = "windows")]
            if let Some(ref dev) = self.touch_device {
                let infos = touch_pinch_step_to_pointer_type_infos(step);
                let _ = unsafe { InjectSyntheticPointerInput(dev.0, &infos) };
            }
            #[cfg(not(target_os = "windows"))]
            let _ = step;
        }
        self.touch_pinch_fallback_latched = false;

        let mt_frame = self.multitouch_state.release_all_frame();
        if !mt_frame.is_empty() {
            #[cfg(target_os = "windows")]
            if let Some(ref dev) = self.multitouch_device {
                let infos: Vec<POINTER_TYPE_INFO> = mt_frame
                    .iter()
                    .copied()
                    .map(multitouch_entry_to_pointer_type_info)
                    .collect();
                let _ = unsafe { InjectSyntheticPointerInput(dev.0, &infos) };
            }
            #[cfg(not(target_os = "windows"))]
            let _ = mt_frame;
        }
        self.multitouch_stroke_mouse_fallback = false;
        self.release_multitouch_fallback_left_button();

        self.release_pinch_virtual_ctrl();
        self.pinch_wheel_acc.reset();
    }

    fn release_pinch_virtual_ctrl(&mut self) {
        if self.pinch_ctrl_held {
            self.pinch_ctrl_held = false;
            if !self.has_ctrl() {
                send_key_mode(InjectedKeyMode::Scancode(false, 0x1D), false);
            }
        }
    }

    /// Injects a Windows Ink stylus event (`0x37 PenEvent`) via lazy
    /// `CreateSyntheticPointerDevice(PT_PEN, 1, POINTER_FEEDBACK_DEFAULT)` +
    /// `InjectSyntheticPointerInput`, falling back automatically to absolute mouse injection on
    /// Secure Desktop (`Winlogon`) or if Windows rejects synthetic pointer creation.
    pub fn inject_pen(
        &mut self,
        monitor: &MonitorInfo,
        event: NativePenEvent,
        on_secure_desktop: bool,
    ) {
        const RETRY_COOLDOWN: Duration = Duration::from_secs(2);
        let clean = event.sanitized();
        let max_x = monitor.width.saturating_sub(1) as i32;
        let max_y = monitor.height.saturating_sub(1) as i32;
        let lx = clean.x.clamp(0, max_x);
        let ly = clean.y.clamp(0, max_y);
        let gx = monitor.x.saturating_add(lx);
        let gy = monitor.y.saturating_add(ly);

        if !self.pen_state.in_contact && !self.pen_fallback_down {
            self.pen_stroke_mouse_fallback = false;
        }

        let steps = self.pen_state.transition(gx, gy, &clean);
        if steps.is_empty() {
            return;
        }

        #[cfg(target_os = "windows")]
        {
            let retry_ok = self
                .pen_device_retry_after
                .is_none_or(|deadline| Instant::now() >= deadline);
            if !on_secure_desktop && !self.pen_stroke_mouse_fallback && retry_ok {
                if self.pen_device.is_none() {
                    match unsafe {
                        CreateSyntheticPointerDevice(PT_PEN, 1, POINTER_FEEDBACK_DEFAULT)
                    } {
                        Ok(h) => {
                            self.pen_device = Some(SyntheticPointerDeviceGuard(h));
                            self.pen_device_retry_after = None;
                        }
                        Err(err) => {
                            self.pen_device_retry_after = Some(Instant::now() + RETRY_COOLDOWN);
                            tracing::debug!(
                                "CreateSyntheticPointerDevice(PT_PEN) unavailable ({err}); using mouse fallback"
                            );
                        }
                    }
                }
                if let Some(ref dev) = self.pen_device {
                    let mut all_ok = true;
                    for &step in &steps {
                        let info = pen_step_to_pointer_type_info(step);
                        if let Err(err) = unsafe { InjectSyntheticPointerInput(dev.0, &[info]) } {
                            tracing::debug!(
                                "InjectSyntheticPointerInput(PT_PEN) failed ({err}); falling back to mouse"
                            );
                            all_ok = false;
                            break;
                        }
                    }
                    if all_ok {
                        self.release_pen_fallback_left_button();
                        return;
                    }
                    self.pen_device = None;
                    self.pen_device_retry_after = Some(Instant::now() + RETRY_COOLDOWN);
                }
            }

            // Graceful mouse fallback (Winlogon UAC / Lock Screen or unavailable synthetic pen).
            // Latch mouse-fallback mode for the remainder of an active stroke so subsequent 240 Hz
            // `Move` samples never churn `CreateSyntheticPointerDevice` or inject an illegal
            // `UPDATE|INCONTACT` without `DOWN` into a brand-new synthetic pen device.
            let want_down = self.pen_state.in_contact;
            self.pen_stroke_mouse_fallback = want_down;
            if want_down
                || self.pen_fallback_down
                || matches!(clean.phase, PenPhase::HoverMove | PenPhase::HoverEnter)
            {
                let mask = if want_down {
                    (self.held_buttons & 0x07) | 0x01
                } else {
                    self.held_buttons & 0x06
                };
                self.pen_fallback_down = want_down;
                self.inject_mouse(monitor, lx, ly, mask, 0, 0);
            }
        }

        #[cfg(not(target_os = "windows"))]
        {
            let _ = (on_secure_desktop, steps);
        }
    }

    /// Injects a mobile multi-touch contact frame (`0x3F TouchEvent`, 1..=10 contacts) via a
    /// dedicated lazy `CreateSyntheticPointerDevice(PT_TOUCH, 10, POINTER_FEEDBACK_DEFAULT)`
    /// device (kept separate from the 2-contact pinch device), with automatic primary-finger
    /// mouse fallback on Secure Desktop (`Winlogon`) or when synthetic touch creation fails.
    pub fn inject_touch(
        &mut self,
        monitor: &MonitorInfo,
        event: TouchEventPayload,
        on_secure_desktop: bool,
    ) {
        const RETRY_COOLDOWN: Duration = Duration::from_secs(2);

        if !self.multitouch_state.is_active() && !self.multitouch_fallback_down {
            self.multitouch_stroke_mouse_fallback = false;
        }

        let (frame, primary_fallback_pos) = self.multitouch_state.transition(monitor, &event);
        if frame.is_empty() {
            return;
        }

        #[cfg(target_os = "windows")]
        {
            let retry_ok = self
                .multitouch_device_retry_after
                .is_none_or(|deadline| Instant::now() >= deadline);
            if !on_secure_desktop && !self.multitouch_stroke_mouse_fallback && retry_ok {
                if self.multitouch_device.is_none() {
                    match unsafe {
                        CreateSyntheticPointerDevice(
                            PT_TOUCH,
                            MAX_TOUCH_CONTACTS_PER_EVENT as u32,
                            POINTER_FEEDBACK_DEFAULT,
                        )
                    } {
                        Ok(h) => {
                            self.multitouch_device = Some(SyntheticPointerDeviceGuard(h));
                            self.multitouch_device_retry_after = None;
                        }
                        Err(err) => {
                            self.multitouch_device_retry_after =
                                Some(Instant::now() + RETRY_COOLDOWN);
                            tracing::debug!(
                                "CreateSyntheticPointerDevice(PT_TOUCH, 10) unavailable ({err}); using primary-finger mouse fallback"
                            );
                        }
                    }
                }
                if let Some(ref dev) = self.multitouch_device {
                    let infos: Vec<POINTER_TYPE_INFO> = frame
                        .iter()
                        .copied()
                        .map(multitouch_entry_to_pointer_type_info)
                        .collect();
                    if unsafe { InjectSyntheticPointerInput(dev.0, &infos) }.is_ok() {
                        self.release_multitouch_fallback_left_button();
                        return;
                    }
                    tracing::debug!(
                        "InjectSyntheticPointerInput(PT_TOUCH, multi) failed; falling back to mouse"
                    );
                    self.multitouch_device = None;
                    self.multitouch_device_retry_after = Some(Instant::now() + RETRY_COOLDOWN);
                }
            }

            // Graceful primary-finger mouse fallback on Secure Desktop (`Winlogon`) or when
            // synthetic touch is unavailable. Latch for the remainder of the active touch gesture
            // so secondary fingers never inject illegal mid-gesture `UPDATE|INCONTACT` frames.
            let want_down = self.multitouch_state.is_active();
            self.multitouch_stroke_mouse_fallback = want_down;
            if let Some((lx, ly)) = primary_fallback_pos {
                if want_down || self.multitouch_fallback_down {
                    let mask = if want_down {
                        (self.held_buttons & 0x07) | 0x01
                    } else {
                        self.held_buttons & 0x06
                    };
                    self.multitouch_fallback_down = want_down;
                    self.inject_mouse(monitor, lx, ly, mask, 0, 0);
                }
            } else if !want_down {
                self.release_multitouch_fallback_left_button();
            }
        }

        #[cfg(not(target_os = "windows"))]
        {
            let _ = (on_secure_desktop, frame, primary_fallback_pos);
        }
    }

    /// Injects a trackpad pinch-to-zoom gesture (`0x38 PinchGestureEvent`):
    /// - Default (`!prefer_touch_pinch`) or Secure Desktop fallback: smooth `Ctrl + High-Res Wheel`
    ///   preserving user-held physical `Ctrl`.
    /// - Optional (`prefer_touch_pinch`): lazy 2-finger synthetic touch (`PT_TOUCH`, 2 contacts)
    ///   expanding/contracting symmetrically around `(gx, gy)` with automatic fallback to `Ctrl+Wheel`.
    pub fn inject_pinch(
        &mut self,
        monitor: &MonitorInfo,
        event: NativePinchGestureEvent,
        on_secure_desktop: bool,
    ) {
        self.dispatch_pinch_inner(
            monitor,
            event,
            on_secure_desktop,
            |this, step| {
                #[cfg(target_os = "windows")]
                {
                    if this.touch_device.is_none() {
                        match unsafe {
                            CreateSyntheticPointerDevice(PT_TOUCH, 2, POINTER_FEEDBACK_NONE)
                        } {
                            Ok(h) => {
                                this.touch_device = Some(SyntheticPointerDeviceGuard(h));
                                this.touch_device_retry_after = None;
                            }
                            Err(err) => {
                                tracing::debug!(
                                    "CreateSyntheticPointerDevice(PT_TOUCH) unavailable ({err}); falling back to Ctrl+Wheel"
                                );
                                return false;
                            }
                        }
                    }
                    if let Some(ref dev) = this.touch_device {
                        let infos = touch_pinch_step_to_pointer_type_infos(step);
                        if unsafe { InjectSyntheticPointerInput(dev.0, &infos) }.is_ok() {
                            return true;
                        }
                        this.touch_device = None;
                    }
                    false
                }
                #[cfg(not(target_os = "windows"))]
                {
                    let _ = (this, step);
                    true
                }
            },
            |pressed| {
                send_key_mode(InjectedKeyMode::Scancode(false, 0x1D), pressed);
            },
            |this, lx, ly, wheel_y| {
                this.inject_mouse(monitor, lx, ly, this.held_buttons & 0x07, wheel_y, 0);
            },
        );
    }

    fn dispatch_pinch_inner<FTouch, FCtrl, FWheel>(
        &mut self,
        monitor: &MonitorInfo,
        event: NativePinchGestureEvent,
        on_secure_desktop: bool,
        mut try_touch: FTouch,
        mut send_ctrl: FCtrl,
        mut send_wheel: FWheel,
    ) where
        FTouch: FnMut(&mut Self, TouchPinchStep) -> bool,
        FCtrl: FnMut(bool),
        FWheel: FnMut(&mut Self, i32, i32, i16),
    {
        const RETRY_COOLDOWN: Duration = Duration::from_secs(2);
        let clean = event.sanitized();
        let max_x = monitor.width.saturating_sub(1) as i32;
        let max_y = monitor.height.saturating_sub(1) as i32;
        let lx = clean.x.clamp(0, max_x);
        let ly = clean.y.clamp(0, max_y);

        if clean.phase == PinchPhase::Start {
            self.touch_pinch_fallback_latched = false;
        }

        let retry_ok = self
            .touch_device_retry_after
            .is_none_or(|deadline| Instant::now() >= deadline);
        let want_touch = clean.prefer_touch_pinch()
            && !on_secure_desktop
            && !self.touch_pinch_fallback_latched
            && retry_ok;

        if want_touch {
            if let Some(step) = self.touch_pinch_state.transition(monitor, &clean) {
                if try_touch(self, step) {
                    // Only tear down any prior Ctrl+Wheel state AFTER PT_TOUCH succeeds.
                    if self.pinch_ctrl_held {
                        self.pinch_ctrl_held = false;
                        if !self.has_ctrl() {
                            send_ctrl(false);
                        }
                    }
                    self.pinch_wheel_acc.reset();
                    return;
                }
                // Roll back active touch state and latch Ctrl+Wheel fallback for this gesture.
                self.touch_pinch_state.active = false;
                self.touch_pinch_fallback_latched = true;
                self.touch_device_retry_after = Some(Instant::now() + RETRY_COOLDOWN);
            } else {
                return;
            }
        } else if let Some(step) = self.touch_pinch_state.release_all_step() {
            let _ = try_touch(self, step);
        }

        // Smooth `Ctrl + High-Res Wheel` mode (default & fallback).
        match clean.phase {
            PinchPhase::Start => {
                self.pinch_wheel_acc.reset();
            }
            PinchPhase::Update => {
                let wheel_y = self.pinch_wheel_acc.accumulate_ppm(clean.scale_delta_ppm);
                if wheel_y != 0 {
                    if !self.has_ctrl() && !self.pinch_ctrl_held {
                        send_ctrl(true);
                        self.pinch_ctrl_held = true;
                    }
                    send_wheel(self, lx, ly, wheel_y);
                }
            }
            PinchPhase::End | PinchPhase::Cancel => {
                self.touch_pinch_fallback_latched = false;
                if self.pinch_ctrl_held {
                    self.pinch_ctrl_held = false;
                    if !self.has_ctrl() {
                        send_ctrl(false);
                    }
                }
                self.pinch_wheel_acc.reset();
            }
        }
    }

    pub fn inject_key(&mut self, keysym: u32, pressed: bool) {
        let mode = if pressed {
            // Compute injection mode BEFORE inserting so we know current modifier chord accurately.
            let chosen = choose_key_injection_mode(
                keysym,
                self.has_ctrl(),
                self.has_alt(),
                self.has_win(),
                self.has_shift(),
                is_host_caps_lock_on(),
                resolve_foreground_layout_scancode,
            );

            if let Some(m) = chosen {
                // If Shift toggled while a physical letter key stayed held (e.g. 'w' -> 'W' repeat),
                // release any prior opposite-case mode if different before replacing so no key
                // mode is leaked on Windows.
                if let Some(alt) = opposite_ascii_letter_keysym(keysym)
                    && let Some(prev_alt) = self.active_keys.remove(&alt)
                    && prev_alt != m
                {
                    send_key_mode(prev_alt, false);
                }
                if let Some(&prev_mode) = self.active_keys.get(&keysym)
                    && prev_mode != m
                {
                    send_key_mode(prev_mode, false);
                }
                if self.active_keys.contains_key(&keysym) || self.active_keys.len() < MAX_ACTIVE_KEYS {
                    self.active_keys.insert(keysym, m);
                }
            }
            chosen
        } else if let Some(recorded) = self.active_keys.remove(&keysym).or_else(|| {
            // Handle Shift pressed/released mid-hold: pressing 'w' then holding Shift then releasing
            // sends key-up for 'W' (0x0057) instead of 'w' (0x0077) — release the matching active key
            // so WASD / sprint combos never get stuck.
            opposite_ascii_letter_keysym(keysym).and_then(|alt| self.active_keys.remove(&alt))
        }).or_else(|| {
            // Handle shifted symbol/digit key-up (e.g. press '1', hold Shift, release '!') by
            // matching any held key that resolved to the same hardware scancode.
            let target_sc = keysym_to_printable_char(keysym)
                .and_then(resolve_foreground_layout_scancode)
                .map(|m| InjectedKeyMode::Scancode(m.extended, m.scancode))
                .or_else(|| {
                    keysym_to_rdp_scancode(keysym)
                        .map(|(ext, sc)| InjectedKeyMode::Scancode(ext, sc))
                })?;
            let matching_ks = self
                .active_keys
                .iter()
                .find_map(|(&ks, &mode)| (mode == target_sc).then_some(ks))?;
            self.active_keys.remove(&matching_ks)
        }) {
            // Release using the EXACT mode (Scancode vs Unicode) used on press, even if
            // Ctrl/Alt/Win/Shift was released first.
            Some(recorded)
        } else {
            // Unpaired key-up fallback uses the same layout-aware scancode classifier.
            choose_key_injection_mode(
                keysym,
                self.has_ctrl(),
                self.has_alt(),
                self.has_win(),
                self.has_shift(),
                is_host_caps_lock_on(),
                resolve_foreground_layout_scancode,
            )
        };

        if !pressed && (keysym == 0xFFE3 || keysym == 0xFFE4) {
            self.pinch_ctrl_held = false;
        }
        if let Some(m) = mode {
            send_key_mode(m, pressed);
        }
    }

    /// Release all held mouse buttons, active pen/touch contacts, virtual pinch Ctrl, and keys
    /// (non-modifiers first, then modifiers) so disconnect or host shutdown never leaves stuck input.
    pub fn release_all(&mut self) {
        self.reset_synthetic_pointer_devices();

        #[cfg(target_os = "windows")]
        {
            if self.held_buttons != 0 {
                let actions = build_release_button_actions(self.held_buttons);
                let mut inputs = [INPUT::default(); 5];
                let mut count = 0usize;
                for action in actions {
                    if count >= inputs.len() {
                        break;
                    }
                    inputs[count] = relative_mouse_action_to_win32(action);
                    count += 1;
                }
                send_win32_inputs(&inputs[..count]);
                self.held_buttons = 0;
            }
        }

        let drained: Vec<(u32, InjectedKeyMode)> = self.active_keys.drain().collect();
        for &(ks, mode) in &drained {
            if !is_modifier_keysym(ks) {
                send_key_mode(mode, false);
            }
        }
        for &(ks, mode) in &drained {
            if is_modifier_keysym(ks) {
                send_key_mode(mode, false);
            }
        }
    }
}

fn send_key_mode(mode: InjectedKeyMode, pressed: bool) {
    #[cfg(target_os = "windows")]
    match mode {
        InjectedKeyMode::Scancode(extended, scancode) => {
            let mut flags = KEYEVENTF_SCANCODE;
            if extended {
                flags |= KEYEVENTF_EXTENDEDKEY;
            }
            if !pressed {
                flags |= KEYEVENTF_KEYUP;
            }
            let input = INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VIRTUAL_KEY(0),
                        wScan: scancode as u16,
                        dwFlags: flags,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            };
            send_win32_inputs(&[input]);
        }
        InjectedKeyMode::Unicode(ch) => {
            let mut utf16 = [0u16; 2];
            let encoded = ch.encode_utf16(&mut utf16);
            let mut flags = KEYEVENTF_UNICODE;
            if !pressed {
                flags |= KEYEVENTF_KEYUP;
            }
            let mut inputs = [INPUT::default(); 2];
            for (slot, &unit) in inputs.iter_mut().zip(encoded.iter()) {
                *slot = INPUT {
                    r#type: INPUT_KEYBOARD,
                    Anonymous: INPUT_0 {
                        ki: KEYBDINPUT {
                            wVk: VIRTUAL_KEY(0),
                            wScan: unit,
                            dwFlags: flags,
                            time: 0,
                            dwExtraInfo: 0,
                        },
                    },
                };
            }
            send_win32_inputs(&inputs[..encoded.len()]);
        }
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = (mode, pressed);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct LayoutScancodeMapping {
    extended: bool,
    scancode: u8,
    needs_shift: bool,
    needs_ctrl_or_alt: bool,
}

fn opposite_ascii_letter_keysym(keysym: u32) -> Option<u32> {
    match keysym {
        0x0041..=0x005A | 0x0061..=0x007A => Some(keysym ^ 0x20),
        _ => None,
    }
}

#[cfg(target_os = "windows")]
fn is_host_caps_lock_on() -> bool {
    // Drain any queued thread messages so `GetKeyState` reflects the live toggle state even on a
    // dedicated background input thread with no HWND message loop.
    unsafe {
        let mut msg = MSG::default();
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {}
        (GetKeyState(i32::from(VK_CAPITAL.0)) & 1) != 0
    }
}

#[cfg(not(target_os = "windows"))]
fn is_host_caps_lock_on() -> bool {
    false
}

/// Resolves an ASCII graphic character (`0x21..=0x7E`) to the active foreground window's
/// hardware scan code via `VkKeyScanExW` + `MapVirtualKeyExW(MAPVK_VK_TO_VSC_EX)`.
/// Skips dead keys (`MAPVK_VK_TO_CHAR` bit 31) so international dead-key accents fall back to
/// exact `KEYEVENTF_UNICODE` without swallowing the next typed character.
#[cfg(target_os = "windows")]
fn resolve_foreground_layout_scancode(ch: char) -> Option<LayoutScancodeMapping> {
    if !ch.is_ascii_graphic() {
        return None;
    }
    let hwnd = unsafe { GetForegroundWindow() };
    let thread_id = if !hwnd.0.is_null() {
        unsafe { GetWindowThreadProcessId(hwnd, None) }
    } else {
        0
    };
    let mut hkl = unsafe { GetKeyboardLayout(thread_id) };
    if hkl.is_invalid() {
        // UWP/ApplicationFrameHost, conhost, and cross-privilege foreground windows can return
        // a null HKL; fall back to the host input thread's active layout instead of degrading
        // WASD/ASCII keys to VK_PACKET.
        hkl = unsafe { GetKeyboardLayout(0) };
    }
    let vk_scan = unsafe { VkKeyScanExW(ch as u16, hkl) };
    if vk_scan == -1 {
        return None;
    }
    let raw = vk_scan as u16;
    let vk = u32::from(raw & 0xFF);
    let shift_state = (raw >> 8) & 0xFF;

    // Never inject a layout dead key as a raw scancode — it would wait for a second keystroke.
    let mapped_char = unsafe { MapVirtualKeyExW(vk, MAPVK_VK_TO_CHAR, Some(hkl)) };
    if (mapped_char & 0x8000_0000) != 0 {
        return None;
    }

    let vsc = unsafe { MapVirtualKeyExW(vk, MAPVK_VK_TO_VSC_EX, Some(hkl)) };
    let low = (vsc & 0xFF) as u8;
    if vsc == 0 || low == 0 {
        return None;
    }
    let prefix = (vsc >> 8) & 0xFF;
    let extended = prefix == 0xE0 || prefix == 0xE1;
    Some(LayoutScancodeMapping {
        extended,
        scancode: low,
        needs_shift: (shift_state & 0x01) != 0,
        // Route any non-Shift modifier (Ctrl, Alt/AltGr, Hankaku, layout-specific bits) through
        // exact Unicode injection instead of a bare scancode.
        needs_ctrl_or_alt: (shift_state & !0x01) != 0,
    })
}

#[cfg(not(target_os = "windows"))]
fn resolve_foreground_layout_scancode(ch: char) -> Option<LayoutScancodeMapping> {
    if !ch.is_ascii_graphic() {
        return None;
    }
    let (extended, scancode) = keysym_to_rdp_scancode(ch as u32)?;
    Some(LayoutScancodeMapping {
        extended,
        scancode,
        needs_shift: ch.is_ascii_uppercase(),
        needs_ctrl_or_alt: false,
    })
}

/// Chooses between hardware scan codes (`KEYEVENTF_SCANCODE`) and exact Unicode text injection
/// (`KEYEVENTF_UNICODE`).
///
/// Games (WebGL/three.js `KeyboardEvent.code`, DirectInput, Raw Input, SDL, Unreal/Unity) read
/// hardware scan codes and ignore `VK_PACKET` (`KEYEVENTF_UNICODE`, scan code `0x00`). We therefore
/// inject `Space`, special keys, modifier chords, and layout-verified ASCII keys (`w`/`a`/`s`/`d`,
/// digits, matching punctuation, and shifted uppercase) as real hardware scan codes while keeping
/// `KEYEVENTF_UNICODE` for non-ASCII characters, AltGr symbols, dead keys, and unshifted uppercase
/// text sent by mobile auto-capitalization or text paste.
fn choose_key_injection_mode<F>(
    keysym: u32,
    has_ctrl: bool,
    has_alt: bool,
    has_win: bool,
    has_shift: bool,
    caps_lock_on: bool,
    mut resolve_layout: F,
) -> Option<InjectedKeyMode>
where
    F: FnMut(char) -> Option<LayoutScancodeMapping>,
{
    let is_special = (0xFE00..=0xFFFF).contains(&keysym);
    let modifier_chord = has_ctrl || has_alt || has_win;

    if (is_special || keysym == 0x0020)
        && let Some((extended, scancode)) = keysym_to_rdp_scancode(keysym)
    {
        return Some(InjectedKeyMode::Scancode(extended, scancode));
    }

    if modifier_chord {
        if let Some(ch) = keysym_to_printable_char(keysym)
            && ch.is_ascii_graphic()
            && let Some(m) = resolve_layout(ch.to_ascii_lowercase())
            && !m.needs_ctrl_or_alt
        {
            return Some(InjectedKeyMode::Scancode(m.extended, m.scancode));
        }
        if let Some((extended, scancode)) = keysym_to_rdp_scancode(keysym) {
            return Some(InjectedKeyMode::Scancode(extended, scancode));
        }
    }

    if let Some(ch) = keysym_to_printable_char(keysym) {
        if ch.is_ascii_graphic()
            && let Some(m) = resolve_layout(ch)
            && !m.needs_ctrl_or_alt
        {
            let use_scancode = if ch.is_ascii_lowercase() {
                // Prefer hardware scancode for lowercase letters when Caps Lock is off (including
                // Gaming Keymap Shift+lowercase sprint), AND when Caps Lock + Shift cancel each
                // other out back to lowercase. When Caps Lock is ON without Shift, keep exact
                // Unicode so lowercase typing doesn't flip to UPPERCASE.
                !m.needs_shift && (!caps_lock_on || has_shift)
            } else if ch.is_ascii_uppercase() {
                // Hardware scancode produces uppercase iff Shift XOR CapsLock is active; otherwise
                // (unshifted mobile auto-cap / Shift+CapsLock) keep exact Unicode so case holds.
                has_shift != caps_lock_on
            } else if ch.is_ascii_digit() {
                // Hardware Digit0-Digit9 on QWERTY/UK/DE/ES/IT/JP; falls back to Unicode on
                // unshifted AZERTY where digits require Shift.
                !m.needs_shift || has_shift
            } else {
                // Punctuation uses hardware scancode only when host layout Shift state matches.
                m.needs_shift == has_shift
            };

            if use_scancode {
                return Some(InjectedKeyMode::Scancode(m.extended, m.scancode));
            }
        }
        return Some(InjectedKeyMode::Unicode(ch));
    }

    keysym_to_rdp_scancode(keysym).map(|(ext, sc)| InjectedKeyMode::Scancode(ext, sc))
}

fn keysym_to_printable_char(keysym: u32) -> Option<char> {
    if (0x0020..=0x007E).contains(&keysym) || (0x00A0..=0x00FF).contains(&keysym) {
        return char::from_u32(keysym);
    }
    if (0x0100_0000..=0x0110_FFFF).contains(&keysym) {
        return char::from_u32(keysym - 0x0100_0000);
    }
    None
}

#[cfg(target_os = "windows")]
fn make_mouse_input(
    dx: i32,
    dy: i32,
    mouse_data: u32,
    dw_flags: windows::Win32::UI::Input::KeyboardAndMouse::MOUSE_EVENT_FLAGS,
) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: mouse_data,
                dwFlags: dw_flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

#[cfg(target_os = "windows")]
fn relative_mouse_action_to_win32(action: RelativeMouseAction) -> INPUT {
    match action {
        RelativeMouseAction::Move { dx, dy } => make_mouse_input(dx, dy, 0, MOUSEEVENTF_MOVE),
        RelativeMouseAction::LeftDown => make_mouse_input(0, 0, 0, MOUSEEVENTF_LEFTDOWN),
        RelativeMouseAction::LeftUp => make_mouse_input(0, 0, 0, MOUSEEVENTF_LEFTUP),
        RelativeMouseAction::MiddleDown => make_mouse_input(0, 0, 0, MOUSEEVENTF_MIDDLEDOWN),
        RelativeMouseAction::MiddleUp => make_mouse_input(0, 0, 0, MOUSEEVENTF_MIDDLEUP),
        RelativeMouseAction::RightDown => make_mouse_input(0, 0, 0, MOUSEEVENTF_RIGHTDOWN),
        RelativeMouseAction::RightUp => make_mouse_input(0, 0, 0, MOUSEEVENTF_RIGHTUP),
        RelativeMouseAction::X1Down => {
            make_mouse_input(0, 0, u32::from(XBUTTON1), MOUSEEVENTF_XDOWN)
        }
        RelativeMouseAction::X1Up => make_mouse_input(0, 0, u32::from(XBUTTON1), MOUSEEVENTF_XUP),
        RelativeMouseAction::X2Down => {
            make_mouse_input(0, 0, u32::from(XBUTTON2), MOUSEEVENTF_XDOWN)
        }
        RelativeMouseAction::X2Up => make_mouse_input(0, 0, u32::from(XBUTTON2), MOUSEEVENTF_XUP),
        RelativeMouseAction::WheelY(dy) => {
            make_mouse_input(0, 0, dy as i32 as u32, MOUSEEVENTF_WHEEL)
        }
        RelativeMouseAction::WheelX(dx) => {
            make_mouse_input(0, 0, dx as i32 as u32, MOUSEEVENTF_HWHEEL)
        }
    }
}

#[cfg(target_os = "windows")]
fn pen_step_to_pointer_type_info(step: PenInjectionStep) -> POINTER_TYPE_INFO {
    let (gx, gy, flags, pen_flags_raw, pressure, tilt_x, tilt_y, rotation) = match step {
        PenInjectionStep::Hover {
            gx,
            gy,
            pen_flags,
            tilt_x,
            tilt_y,
            rotation,
        } => (
            gx,
            gy,
            POINTER_FLAG_UPDATE
                | POINTER_FLAG_INRANGE
                | POINTER_FLAG_PRIMARY
                | POINTER_FLAG_CONFIDENCE,
            pen_flags,
            0,
            tilt_x,
            tilt_y,
            rotation,
        ),
        PenInjectionStep::Down {
            gx,
            gy,
            pen_flags,
            pressure,
            tilt_x,
            tilt_y,
            rotation,
        } => (
            gx,
            gy,
            POINTER_FLAG_DOWN
                | POINTER_FLAG_INRANGE
                | POINTER_FLAG_INCONTACT
                | POINTER_FLAG_PRIMARY
                | POINTER_FLAG_CONFIDENCE,
            pen_flags,
            pressure.min(PEN_PRESSURE_MAX),
            tilt_x,
            tilt_y,
            rotation,
        ),
        PenInjectionStep::Move {
            gx,
            gy,
            pen_flags,
            pressure,
            tilt_x,
            tilt_y,
            rotation,
        } => (
            gx,
            gy,
            POINTER_FLAG_UPDATE
                | POINTER_FLAG_INRANGE
                | POINTER_FLAG_INCONTACT
                | POINTER_FLAG_PRIMARY
                | POINTER_FLAG_CONFIDENCE,
            pen_flags,
            pressure.min(PEN_PRESSURE_MAX),
            tilt_x,
            tilt_y,
            rotation,
        ),
        PenInjectionStep::Up {
            gx,
            gy,
            pen_flags,
            tilt_x,
            tilt_y,
            rotation,
        } => (
            gx,
            gy,
            POINTER_FLAG_UP
                | POINTER_FLAG_INRANGE
                | POINTER_FLAG_PRIMARY
                | POINTER_FLAG_CONFIDENCE,
            pen_flags,
            0,
            tilt_x,
            tilt_y,
            rotation,
        ),
        PenInjectionStep::Leave { gx, gy } => (gx, gy, POINTER_FLAG_UPDATE, 0, 0, 0, 0, 0),
        PenInjectionStep::Cancel {
            gx,
            gy,
            was_in_contact,
        } => (
            gx,
            gy,
            if was_in_contact {
                POINTER_FLAG_UP | POINTER_FLAG_CANCELED
            } else {
                POINTER_FLAG_UPDATE | POINTER_FLAG_CANCELED
            },
            0,
            0,
            0,
            0,
            0,
        ),
    };

    let mut win_pen_flags = 0u32;
    if (pen_flags_raw & PEN_FLAG_BARREL) != 0 {
        win_pen_flags |= WIN_PEN_FLAG_BARREL;
    }
    if (pen_flags_raw & PEN_FLAG_INVERTED) != 0 {
        win_pen_flags |= WIN_PEN_FLAG_INVERTED;
    }
    if (pen_flags_raw & PEN_FLAG_ERASER) != 0 {
        win_pen_flags |= WIN_PEN_FLAG_ERASER;
    }

    let mut info = POINTER_TYPE_INFO {
        r#type: PT_PEN,
        Anonymous: POINTER_TYPE_INFO_0::default(),
    };
    info.Anonymous.penInfo = POINTER_PEN_INFO {
        pointerInfo: POINTER_INFO {
            pointerType: PT_PEN,
            pointerId: 1,
            pointerFlags: flags,
            ptPixelLocation: POINT { x: gx, y: gy },
            ..Default::default()
        },
        penFlags: win_pen_flags,
        penMask: PEN_MASK_PRESSURE | PEN_MASK_TILT_X | PEN_MASK_TILT_Y | PEN_MASK_ROTATION,
        pressure: u32::from(pressure),
        rotation: u32::from(rotation.min(PEN_ROTATION_MAX)),
        tiltX: i32::from(tilt_x.clamp(-PEN_TILT_MAX, PEN_TILT_MAX)),
        tiltY: i32::from(tilt_y.clamp(-PEN_TILT_MAX, PEN_TILT_MAX)),
    };
    info
}

#[cfg(target_os = "windows")]
fn touch_pinch_step_to_pointer_type_infos(step: TouchPinchStep) -> [POINTER_TYPE_INFO; 2] {
    let ((x1, y1), (x2, y2), base_flags): ((i32, i32), (i32, i32), POINTER_FLAGS) = match step {
        TouchPinchStep::Down { p1, p2 } => (
            p1,
            p2,
            POINTER_FLAG_DOWN | POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT,
        ),
        TouchPinchStep::Update { p1, p2 } => (
            p1,
            p2,
            POINTER_FLAG_UPDATE | POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT,
        ),
        TouchPinchStep::Up { p1, p2, canceled } => (
            p1,
            p2,
            if canceled {
                POINTER_FLAG_UP | POINTER_FLAG_CANCELED
            } else {
                POINTER_FLAG_UP
            },
        ),
    };

    let make = |id: u32, x: i32, y: i32, primary: bool| -> POINTER_TYPE_INFO {
        let mut info = POINTER_TYPE_INFO {
            r#type: PT_TOUCH,
            Anonymous: POINTER_TYPE_INFO_0::default(),
        };
        info.Anonymous.touchInfo = POINTER_TOUCH_INFO {
            pointerInfo: POINTER_INFO {
                pointerType: PT_TOUCH,
                pointerId: id,
                pointerFlags: if primary {
                    base_flags | POINTER_FLAG_PRIMARY
                } else {
                    base_flags
                },
                ptPixelLocation: POINT { x, y },
                ..Default::default()
            },
            touchFlags: 0,
            touchMask: TOUCH_MASK_CONTACTAREA,
            rcContact: RECT {
                left: x.saturating_sub(2),
                top: y.saturating_sub(2),
                right: x.saturating_add(2),
                bottom: y.saturating_add(2),
            },
            rcContactRaw: RECT::default(),
            orientation: 90,
            pressure: 512,
        };
        info
    };

    [make(1, x1, y1, true), make(2, x2, y2, false)]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MultiTouchContactFlags {
    Down,
    Update,
    Up,
    Cancel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MultiTouchFrameEntry {
    pub pointer_id: u32,
    pub gx: i32,
    pub gy: i32,
    pub contact_w: u16,
    pub contact_h: u16,
    pub pressure: u16,
    pub flags: MultiTouchContactFlags,
    pub primary: bool,
}

#[derive(Debug, Clone, Copy)]
struct ActiveTouchContact {
    pointer_id: u32,
    gx: i32,
    gy: i32,
    lx: i32,
    ly: i32,
    contact_w: u16,
    contact_h: u16,
    pressure: u16,
}

/// Pure-Rust Win32 multi-touch contact state machine (`1..=10` simultaneous fingers).
///
/// Enforces Windows `InjectSyntheticPointerInput` invariants:
/// - Maps arbitrary client `contact_id: u32` values into compact Win32 `pointerId` slots `1..=10`.
/// - Deduplicates duplicate `contact_id` entries within a single wire packet.
/// - Emits EVERY currently active contact in EVERY frame (unmentioned active contacts are carried
///   forward as `UPDATE | INRANGE | INCONTACT`).
/// - Prevents illegal duplicate `DOWN`, promotes unseen `Move` to `DOWN`, ignores orphan `Up`/`Cancel`,
///   and reassigns `POINTER_FLAG_PRIMARY` cleanly when the primary finger lifts.
#[derive(Debug, Default)]
pub(crate) struct MultiTouchInjectionState {
    contacts: HashMap<u32, ActiveTouchContact>,
    used_pointer_ids: [bool; MAX_TOUCH_CONTACTS_PER_EVENT + 1],
    primary_contact_id: Option<u32>,
}

impl MultiTouchInjectionState {
    pub fn is_active(&self) -> bool {
        !self.contacts.is_empty()
    }

    fn alloc_pointer_id(&mut self) -> Option<u32> {
        for (pid, used) in self.used_pointer_ids.iter_mut().enumerate().skip(1) {
            if !*used {
                *used = true;
                return Some(pid as u32);
            }
        }
        None
    }

    fn free_pointer_id(&mut self, pid: u32) {
        let idx = pid as usize;
        if (1..=MAX_TOUCH_CONTACTS_PER_EVENT).contains(&idx) {
            self.used_pointer_ids[idx] = false;
        }
    }

    /// Processes one `TouchEventPayload` and returns:
    /// 1. The full synchronized Win32 `POINTER_TYPE_INFO` frame (sorted by `pointer_id`), and
    /// 2. The primary finger's monitor-local `(lx, ly)` position (when updated or lifted) for
    ///    Secure Desktop / unsupported-OS mouse fallback.
    pub fn transition(
        &mut self,
        monitor: &MonitorInfo,
        event: &TouchEventPayload,
    ) -> (Vec<MultiTouchFrameEntry>, Option<(i32, i32)>) {
        if event.contacts.is_empty() {
            return (Vec::new(), None);
        }

        let max_x = monitor.width.saturating_sub(1) as i32;
        let max_y = monitor.height.saturating_sub(1) as i32;

        // Deduplicate duplicate `contact_id` entries within one packet (last entry wins) and
        // sanitize each contact so `InjectSyntheticPointerInput` never sees duplicate `pointerId`s.
        let mut deduped: Vec<versyxdesk_core::desktop::native_proto::TouchContact> =
            Vec::with_capacity(event.contacts.len().min(MAX_TOUCH_CONTACTS_PER_EVENT));
        for raw_c in event.contacts.iter().copied().take(MAX_TOUCH_CONTACTS_PER_EVENT) {
            let c = raw_c.sanitized();
            if let Some(pos) = deduped.iter().position(|e| e.contact_id == c.contact_id) {
                deduped[pos] = c;
            } else {
                deduped.push(c);
            }
        }

        let mut mentioned: HashMap<u32, MultiTouchContactFlags> =
            HashMap::with_capacity(deduped.len());
        let mut to_remove: Vec<u32> = Vec::new();
        let mut primary_pos: Option<(i32, i32)> = None;

        for c in deduped {
            let lx = c.x.clamp(0, max_x);
            let ly = c.y.clamp(0, max_y);
            let gx = monitor.x.saturating_add(lx);
            let gy = monitor.y.saturating_add(ly);
            let cw = c.contact_width.max(4);
            let ch = c.contact_height.max(4);
            let pressure = c.pressure.min(TOUCH_PRESSURE_MAX);

            match c.phase {
                TouchPhase::Down => {
                    if let Some(existing) = self.contacts.get_mut(&c.contact_id) {
                        existing.gx = gx;
                        existing.gy = gy;
                        existing.lx = lx;
                        existing.ly = ly;
                        existing.contact_w = cw;
                        existing.contact_h = ch;
                        existing.pressure = pressure;
                        mentioned.insert(c.contact_id, MultiTouchContactFlags::Update);
                    } else if let Some(pid) = self.alloc_pointer_id() {
                        if self.primary_contact_id.is_none() {
                            self.primary_contact_id = Some(c.contact_id);
                        }
                        self.contacts.insert(
                            c.contact_id,
                            ActiveTouchContact {
                                pointer_id: pid,
                                gx,
                                gy,
                                lx,
                                ly,
                                contact_w: cw,
                                contact_h: ch,
                                pressure,
                            },
                        );
                        mentioned.insert(c.contact_id, MultiTouchContactFlags::Down);
                    }
                }
                TouchPhase::Move => {
                    if let Some(existing) = self.contacts.get_mut(&c.contact_id) {
                        existing.gx = gx;
                        existing.gy = gy;
                        existing.lx = lx;
                        existing.ly = ly;
                        existing.contact_w = cw;
                        existing.contact_h = ch;
                        existing.pressure = pressure;
                        mentioned.insert(c.contact_id, MultiTouchContactFlags::Update);
                    } else if let Some(pid) = self.alloc_pointer_id() {
                        if self.primary_contact_id.is_none() {
                            self.primary_contact_id = Some(c.contact_id);
                        }
                        self.contacts.insert(
                            c.contact_id,
                            ActiveTouchContact {
                                pointer_id: pid,
                                gx,
                                gy,
                                lx,
                                ly,
                                contact_w: cw,
                                contact_h: ch,
                                pressure,
                            },
                        );
                        mentioned.insert(c.contact_id, MultiTouchContactFlags::Down);
                    }
                }
                TouchPhase::Up | TouchPhase::Cancel => {
                    if let Some(existing) = self.contacts.get_mut(&c.contact_id) {
                        existing.gx = gx;
                        existing.gy = gy;
                        existing.lx = lx;
                        existing.ly = ly;
                        existing.contact_w = cw;
                        existing.contact_h = ch;
                        existing.pressure = 0;
                        mentioned.insert(
                            c.contact_id,
                            if c.phase == TouchPhase::Cancel {
                                MultiTouchContactFlags::Cancel
                            } else {
                                MultiTouchContactFlags::Up
                            },
                        );
                        to_remove.push(c.contact_id);
                    }
                }
            }
        }

        if mentioned.is_empty() {
            return (Vec::new(), None);
        }

        if let Some(prim_id) = self.primary_contact_id
            && let Some(c) = self.contacts.get(&prim_id)
        {
            primary_pos = Some((c.lx, c.ly));
        }

        // Emit EVERY active contact (both mentioned and unmentioned active contacts).
        let mut frame: Vec<MultiTouchFrameEntry> = Vec::with_capacity(self.contacts.len());
        for (&cid, contact) in &self.contacts {
            let flags = mentioned
                .get(&cid)
                .copied()
                .unwrap_or(MultiTouchContactFlags::Update);
            frame.push(MultiTouchFrameEntry {
                pointer_id: contact.pointer_id,
                gx: contact.gx,
                gy: contact.gy,
                contact_w: contact.contact_w,
                contact_h: contact.contact_h,
                pressure: contact.pressure,
                flags,
                primary: self.primary_contact_id == Some(cid),
            });
        }
        frame.sort_by_key(|e| e.pointer_id);

        // Remove lifted/canceled contacts and reassign primary if needed.
        for cid in to_remove {
            if let Some(removed) = self.contacts.remove(&cid) {
                self.free_pointer_id(removed.pointer_id);
            }
            if self.primary_contact_id == Some(cid) {
                self.primary_contact_id = None;
            }
        }
        if self.primary_contact_id.is_none() && !self.contacts.is_empty() {
            self.primary_contact_id = self
                .contacts
                .iter()
                .min_by_key(|(_, c)| c.pointer_id)
                .map(|(&cid, _)| cid);
        }

        (frame, primary_pos)
    }

    /// Emits `Cancel` (`POINTER_FLAG_UP | POINTER_FLAG_CANCELED`) for every active contact and
    /// resets the multi-touch table cleanly (called on disconnect, input lock, or desktop switch).
    pub fn release_all_frame(&mut self) -> Vec<MultiTouchFrameEntry> {
        if self.contacts.is_empty() {
            return Vec::new();
        }
        let mut frame: Vec<MultiTouchFrameEntry> = self
            .contacts
            .iter()
            .map(|(&cid, contact)| MultiTouchFrameEntry {
                pointer_id: contact.pointer_id,
                gx: contact.gx,
                gy: contact.gy,
                contact_w: contact.contact_w,
                contact_h: contact.contact_h,
                pressure: 0,
                flags: MultiTouchContactFlags::Cancel,
                primary: self.primary_contact_id == Some(cid),
            })
            .collect();
        frame.sort_by_key(|e| e.pointer_id);
        self.contacts.clear();
        self.used_pointer_ids = [false; MAX_TOUCH_CONTACTS_PER_EVENT + 1];
        self.primary_contact_id = None;
        frame
    }
}

#[cfg(target_os = "windows")]
fn multitouch_entry_to_pointer_type_info(entry: MultiTouchFrameEntry) -> POINTER_TYPE_INFO {
    let base_flags: POINTER_FLAGS = match entry.flags {
        MultiTouchContactFlags::Down => {
            POINTER_FLAG_DOWN
                | POINTER_FLAG_INRANGE
                | POINTER_FLAG_INCONTACT
                | POINTER_FLAG_CONFIDENCE
        }
        MultiTouchContactFlags::Update => {
            POINTER_FLAG_UPDATE
                | POINTER_FLAG_INRANGE
                | POINTER_FLAG_INCONTACT
                | POINTER_FLAG_CONFIDENCE
        }
        MultiTouchContactFlags::Up => POINTER_FLAG_UP,
        MultiTouchContactFlags::Cancel => POINTER_FLAG_UP | POINTER_FLAG_CANCELED,
    };
    let half_w = i32::from(entry.contact_w / 2).max(2);
    let half_h = i32::from(entry.contact_h / 2).max(2);
    let mut info = POINTER_TYPE_INFO {
        r#type: PT_TOUCH,
        Anonymous: POINTER_TYPE_INFO_0::default(),
    };
    info.Anonymous.touchInfo = POINTER_TOUCH_INFO {
        pointerInfo: POINTER_INFO {
            pointerType: PT_TOUCH,
            pointerId: entry.pointer_id,
            pointerFlags: if entry.primary {
                base_flags | POINTER_FLAG_PRIMARY
            } else {
                base_flags
            },
            ptPixelLocation: POINT {
                x: entry.gx,
                y: entry.gy,
            },
            ..Default::default()
        },
        touchFlags: 0,
        touchMask: TOUCH_MASK_CONTACTAREA | TOUCH_MASK_PRESSURE,
        rcContact: RECT {
            left: entry.gx.saturating_sub(half_w),
            top: entry.gy.saturating_sub(half_h),
            right: entry.gx.saturating_add(half_w),
            bottom: entry.gy.saturating_add(half_h),
        },
        rcContactRaw: RECT::default(),
        orientation: 90,
        pressure: u32::from(entry.pressure.min(TOUCH_PRESSURE_MAX)),
    };
    info
}

#[cfg(target_os = "windows")]
fn send_win32_inputs(inputs: &[INPUT]) {
    if inputs.is_empty() {
        return;
    }
    unsafe {
        let _ = SendInput(inputs, std::mem::size_of::<INPUT>() as i32);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_mouse_builds_pure_move_5_buttons_and_wheels() {
        let (actions, mask) = build_relative_mouse_actions(0, 42, -17, 0x1F, 120, -60);
        assert_eq!(mask, 0x1F);
        assert_eq!(
            actions,
            vec![
                RelativeMouseAction::Move { dx: 42, dy: -17 },
                RelativeMouseAction::LeftDown,
                RelativeMouseAction::MiddleDown,
                RelativeMouseAction::RightDown,
                RelativeMouseAction::X1Down,
                RelativeMouseAction::X2Down,
                RelativeMouseAction::WheelY(120),
                RelativeMouseAction::WheelX(-60),
            ]
        );

        // Steady hold + motion emits only Move, never re-sending down edges
        let (actions2, mask2) = build_relative_mouse_actions(mask, -5, 3, 0x1F, 0, 0);
        assert_eq!(mask2, 0x1F);
        assert_eq!(actions2, vec![RelativeMouseAction::Move { dx: -5, dy: 3 }]);

        // Releasing X1 + Left emits only those up edges
        let (actions3, mask3) = build_relative_mouse_actions(mask2, 0, 0, 0x16, 0, 0);
        assert_eq!(mask3, 0x16);
        assert_eq!(
            actions3,
            vec![RelativeMouseAction::LeftUp, RelativeMouseAction::X1Up]
        );
    }

    #[test]
    fn relative_mouse_clamps_extreme_deltas_and_masks_reserved_bits() {
        let (actions, mask) = build_relative_mouse_actions(0, i32::MAX, i32::MIN, 0xFF, 0, 0);
        assert_eq!(mask, 0x1F);
        assert_eq!(
            actions[0],
            RelativeMouseAction::Move {
                dx: 32_768,
                dy: -32_768
            }
        );

        let (noop, same_mask) = build_relative_mouse_actions(0x08, 0, 0, 0x08, 0, 0);
        assert!(noop.is_empty());
        assert_eq!(same_mask, 0x08);
    }

    #[test]
    fn release_all_buttons_covers_x1_and_x2() {
        assert_eq!(
            build_release_button_actions(0x1F),
            vec![
                RelativeMouseAction::LeftUp,
                RelativeMouseAction::MiddleUp,
                RelativeMouseAction::RightUp,
                RelativeMouseAction::X1Up,
                RelativeMouseAction::X2Up,
            ]
        );
        assert_eq!(
            build_release_button_actions(0x18),
            vec![RelativeMouseAction::X1Up, RelativeMouseAction::X2Up]
        );
        assert!(build_release_button_actions(0).is_empty());
    }

    #[test]
    fn pen_state_machine_enforces_legal_transitions_and_clean_release() {
        let mut st = PenInjectionState::default();
        let make_ev = |phase, pressure| NativePenEvent {
            monitor_index: 0,
            x: 100,
            y: 200,
            phase,
            pen_flags: PEN_FLAG_BARREL,
            pressure,
            tilt_x: -15,
            tilt_y: 25,
            rotation: 90,
        };

        // Orphan Up / HoverLeave / Cancel while idle emit nothing
        assert!(st.transition(100, 200, &make_ev(PenPhase::Up, 0)).is_empty());
        assert!(st.transition(100, 200, &make_ev(PenPhase::HoverLeave, 0)).is_empty());
        assert!(st.transition(100, 200, &make_ev(PenPhase::Cancel, 0)).is_empty());
        assert!(!st.is_active());

        // Move without Down promotes cleanly to Down
        let s1 = st.transition(100, 200, &make_ev(PenPhase::Move, 512));
        assert!(matches!(s1.as_slice(), [PenInjectionStep::Down { pressure: 512, .. }]));
        assert!(st.in_contact);

        // Duplicate Down downgrades to Move (never emits illegal double DOWN)
        let s2 = st.transition(110, 210, &make_ev(PenPhase::Down, 700));
        assert!(matches!(s2.as_slice(), [PenInjectionStep::Move { pressure: 700, .. }]));

        // HoverMove while in contact lifts contact first, then hovers
        let s3 = st.transition(120, 220, &make_ev(PenPhase::HoverMove, 0));
        assert!(matches!(
            s3.as_slice(),
            [PenInjectionStep::Up { .. }, PenInjectionStep::Hover { .. }]
        ));
        assert!(!st.in_contact);
        assert!(st.in_range);

        // Re-contact then release_all emits Cancel with was_in_contact = true
        let _ = st.transition(130, 230, &make_ev(PenPhase::Down, 900));
        assert_eq!(
            st.release_all_step(),
            Some(PenInjectionStep::Cancel {
                gx: 130,
                gy: 230,
                was_in_contact: true,
            })
        );
        assert!(!st.is_active());
        assert_eq!(st.release_all_step(), None);
    }

    #[test]
    fn touch_pinch_state_expands_contracts_clamps_and_releases_cleanly() {
        let mon = MonitorInfo {
            index: 0,
            name: "DISPLAY1".into(),
            width: 1920,
            height: 1080,
            x: -1920, // left secondary monitor with negative virtual coords
            y: 0,
            primary: false,
            hdr: false,
        };
        let mut st = TouchPinchState::default();
        let start = NativePinchGestureEvent {
            monitor_index: 0,
            x: 960,
            y: 540,
            phase: PinchPhase::Start,
            flags: 0x01,
            scale_delta_ppm: 0,
        };
        let step1 = st.transition(&mon, &start).expect("start step");
        let (p1_a, p2_a) = match step1 {
            TouchPinchStep::Down { p1, p2 } => (p1, p2),
            other => panic!("expected Down, got {other:?}"),
        };
        let span_start = p2_a.0 - p1_a.0;
        assert!(span_start > 0);
        assert!(p1_a.0 >= mon.x && p2_a.0 < mon.x + mon.width as i32);

        // Zoom in (+25%) widens the symmetric span
        let zoom_in = NativePinchGestureEvent {
            phase: PinchPhase::Update,
            scale_delta_ppm: 250_000,
            ..start
        };
        let step2 = st.transition(&mon, &zoom_in).expect("update step");
        let (p1_b, p2_b) = match step2 {
            TouchPinchStep::Update { p1, p2 } => (p1, p2),
            other => panic!("expected Update, got {other:?}"),
        };
        assert!(p2_b.0 - p1_b.0 > span_start);

        // Release all lifts both contacts with canceled=true
        let rel = st.release_all_step().expect("release step");
        assert!(matches!(rel, TouchPinchStep::Up { canceled: true, .. }));
        assert!(!st.active);
        assert!(st.release_all_step().is_none());

        // Cursor at monitor left/right edge (x = 0 and x = width - 1) must still expand & contract
        // cleanly without freezing span at [max_span, max_span].
        for edge_x in [0, (mon.width - 1) as i32] {
            let mut edge_st = TouchPinchState::default();
            let s0 = edge_st
                .transition(
                    &mon,
                    &NativePinchGestureEvent {
                        x: edge_x,
                        phase: PinchPhase::Start,
                        ..start
                    },
                )
                .expect("edge start");
            let (a1, a2) = match s0 {
                TouchPinchStep::Down { p1, p2 } => (p1, p2),
                other => panic!("expected Down, got {other:?}"),
            };
            assert!(a1.0 >= mon.x && a2.0 < mon.x + mon.width as i32);
            let s1 = edge_st
                .transition(
                    &mon,
                    &NativePinchGestureEvent {
                        x: edge_x,
                        phase: PinchPhase::Update,
                        scale_delta_ppm: -300_000,
                        ..start
                    },
                )
                .expect("edge zoom out");
            let (b1, b2) = match s1 {
                TouchPinchStep::Update { p1, p2 } => (p1, p2),
                other => panic!("expected Update, got {other:?}"),
            };
            assert!(
                (b2.0 - b1.0) < (a2.0 - a1.0),
                "pinch out near monitor edge x={edge_x} must shrink finger span"
            );
        }
    }

    #[test]
    fn touch_pinch_fallback_preserves_fractional_wheel_and_never_flaps_ctrl() {
        let mon = MonitorInfo {
            index: 0,
            name: "DISPLAY1".into(),
            width: 1920,
            height: 1080,
            x: 0,
            y: 0,
            primary: true,
            hdr: false,
        };
        let mut inj = InputInjector::default();
        let mut touch_attempts = 0usize;
        let mut ctrl_edges: Vec<bool> = Vec::new();
        let mut wheels: Vec<i16> = Vec::new();

        // Start in TouchPinch mode while synthetic PT_TOUCH fails: must latch fallback and NOT
        // leave touch_pinch_state.active == true or press Ctrl prematurely.
        inj.dispatch_pinch_inner(
            &mon,
            NativePinchGestureEvent {
                monitor_index: 0,
                x: 960,
                y: 540,
                phase: PinchPhase::Start,
                flags: 0x01,
                scale_delta_ppm: 0,
            },
            false,
            |_, _| {
                touch_attempts += 1;
                false
            },
            |p| ctrl_edges.push(p),
            |_, _, _, wy| wheels.push(wy),
        );
        assert_eq!(touch_attempts, 1);
        assert!(!inj.touch_pinch_state.active);
        assert!(inj.touch_pinch_fallback_latched);
        assert!(ctrl_edges.is_empty());

        // Three smooth sub-threshold updates (400 ppm * 3 = 1200 ppm -> 1.44 wheel units -> +1)
        // must accumulate without wiping pinch_wheel_acc, retry PT_TOUCH zero additional times,
        // and press Ctrl exactly once lazily.
        for _ in 0..3 {
            inj.dispatch_pinch_inner(
                &mon,
                NativePinchGestureEvent {
                    monitor_index: 0,
                    x: 960,
                    y: 540,
                    phase: PinchPhase::Update,
                    flags: 0x01,
                    scale_delta_ppm: 400,
                },
                false,
                |_, _| {
                    touch_attempts += 1;
                    false
                },
                |p| ctrl_edges.push(p),
                |_, _, _, wy| wheels.push(wy),
            );
        }
        assert_eq!(touch_attempts, 1, "latched fallback must not retry PT_TOUCH per frame");
        assert_eq!(ctrl_edges, vec![true], "Ctrl must be pressed once lazily without flapping");
        assert_eq!(wheels, vec![1]);

        // End releases Ctrl cleanly and resets fallback latch.
        inj.dispatch_pinch_inner(
            &mon,
            NativePinchGestureEvent {
                monitor_index: 0,
                x: 960,
                y: 540,
                phase: PinchPhase::End,
                flags: 0x01,
                scale_delta_ppm: 0,
            },
            false,
            |_, _| {
                touch_attempts += 1;
                false
            },
            |p| ctrl_edges.push(p),
            |_, _, _, wy| wheels.push(wy),
        );
        assert_eq!(ctrl_edges, vec![true, false]);
        assert!(!inj.touch_pinch_fallback_latched);
    }

    #[test]
    fn pen_fallback_release_clears_held_left_button_on_cancel() {
        let mut inj = InputInjector {
            held_buttons: 0x05, // Left (from pen fallback) + Right
            pen_fallback_down: true,
            ..Default::default()
        };
        assert!(inj.take_pen_fallback_left_release());
        assert!(!inj.pen_fallback_down);
        assert_eq!(inj.held_buttons, 0x04, "only left bit 0x01 cleared");
        // Calling a second time is an idempotent no-op.
        assert!(!inj.take_pen_fallback_left_release());
    }

    #[test]
    fn multitouch_state_enforces_active_set_primary_reassignment_and_release() {
        use versyxdesk_core::desktop::native_proto::TouchContact;

        let mon = MonitorInfo {
            index: 0,
            name: "DISPLAY1".into(),
            width: 1920,
            height: 1080,
            x: -1920,
            y: 100,
            primary: false,
            hdr: false,
        };
        let mut st = MultiTouchInjectionState::default();

        // Orphan Up/Cancel while idle emit nothing.
        let (empty_up, _) = st.transition(
            &mon,
            &TouchEventPayload {
                monitor_index: 0,
                contacts: vec![TouchContact {
                    contact_id: 99,
                    phase: TouchPhase::Up,
                    flags: 0,
                    x: 100,
                    y: 100,
                    contact_width: 24,
                    contact_height: 24,
                    pressure: 0,
                }],
            },
        );
        assert!(empty_up.is_empty());
        assert!(!st.is_active());

        // Finger A (id=100) Down + Finger B (id=200) Move (promoted to Down).
        let (f1, prim1) = st.transition(
            &mon,
            &TouchEventPayload {
                monitor_index: 0,
                contacts: vec![
                    TouchContact {
                        contact_id: 100,
                        phase: TouchPhase::Down,
                        flags: 0,
                        x: 500,
                        y: 400,
                        contact_width: 30,
                        contact_height: 30,
                        pressure: 600,
                    },
                    TouchContact {
                        contact_id: 200,
                        phase: TouchPhase::Move,
                        flags: 0,
                        x: 800,
                        y: 400,
                        contact_width: 28,
                        contact_height: 28,
                        pressure: 500,
                    },
                ],
            },
        );
        assert_eq!(f1.len(), 2);
        assert_eq!(f1[0].pointer_id, 1);
        assert_eq!(f1[0].flags, MultiTouchContactFlags::Down);
        assert!(f1[0].primary);
        assert_eq!((f1[0].gx, f1[0].gy), (-1420, 500));
        assert_eq!(f1[1].pointer_id, 2);
        assert_eq!(f1[1].flags, MultiTouchContactFlags::Down);
        assert!(!f1[1].primary);
        assert_eq!(prim1, Some((500, 400)));

        // Only Finger B moves -> frame MUST still carry Finger A as Update (Windows full active-set invariant).
        let (f2, _) = st.transition(
            &mon,
            &TouchEventPayload {
                monitor_index: 0,
                contacts: vec![TouchContact {
                    contact_id: 200,
                    phase: TouchPhase::Move,
                    flags: 0,
                    x: 820,
                    y: 410,
                    contact_width: 28,
                    contact_height: 28,
                    pressure: 520,
                }],
            },
        );
        assert_eq!(f2.len(), 2);
        assert_eq!(f2[0].pointer_id, 1);
        assert_eq!(f2[0].flags, MultiTouchContactFlags::Update);
        assert!(f2[0].primary);
        assert_eq!(f2[1].pointer_id, 2);
        assert_eq!(f2[1].flags, MultiTouchContactFlags::Update);
        assert_eq!((f2[1].gx, f2[1].gy), (-1100, 510));

        // Duplicate Down for Finger A downgrades to Update, and duplicate contact_id in same packet deduplicates.
        let (f3, _) = st.transition(
            &mon,
            &TouchEventPayload {
                monitor_index: 0,
                contacts: vec![
                    TouchContact {
                        contact_id: 100,
                        phase: TouchPhase::Down,
                        flags: 0,
                        x: 510,
                        y: 400,
                        contact_width: 30,
                        contact_height: 30,
                        pressure: 610,
                    },
                    TouchContact {
                        contact_id: 100,
                        phase: TouchPhase::Up,
                        flags: 0,
                        x: 515,
                        y: 405,
                        contact_width: 30,
                        contact_height: 30,
                        pressure: 0,
                    },
                ],
            },
        );
        assert_eq!(f3.len(), 2);
        assert_eq!(f3[0].pointer_id, 1);
        assert_eq!(f3[0].flags, MultiTouchContactFlags::Up);
        assert!(f3[0].primary);
        assert_eq!(f3[1].pointer_id, 2);
        assert_eq!(f3[1].flags, MultiTouchContactFlags::Update);

        // Finger B is now promoted to primary; release_all_frame cancels it cleanly.
        let rel = st.release_all_frame();
        assert_eq!(rel.len(), 1);
        assert_eq!(rel[0].pointer_id, 2);
        assert_eq!(rel[0].flags, MultiTouchContactFlags::Cancel);
        assert!(rel[0].primary);
        assert!(!st.is_active());
        assert!(st.release_all_frame().is_empty());
    }

    #[test]
    fn multitouch_fallback_release_clears_only_held_left_button() {
        let mut inj = InputInjector {
            held_buttons: 0x05,
            multitouch_fallback_down: true,
            ..Default::default()
        };
        assert!(inj.take_multitouch_fallback_left_release());
        assert!(!inj.multitouch_fallback_down);
        assert_eq!(inj.held_buttons, 0x04);
        assert!(!inj.take_multitouch_fallback_left_release());
    }

    #[test]
    fn gaming_wasd_space_digits_and_shift_combos_use_hardware_scancodes_while_unicode_stays_accurate()
    {
        let qwerty = |ch: char| -> Option<LayoutScancodeMapping> {
            let (sc, needs_shift) = match ch {
                'w' => (0x11, false),
                'W' => (0x11, true),
                'a' => (0x1E, false),
                's' => (0x1F, false),
                'd' => (0x20, false),
                '1' => (0x02, false),
                '!' => (0x02, true),
                '/' => (0x35, false),
                _ => return None,
            };
            Some(LayoutScancodeMapping {
                extended: false,
                scancode: sc,
                needs_shift,
                needs_ctrl_or_alt: false,
            })
        };

        // WASD + Space + digits -> hardware scancodes so browser games (`KeyboardEvent.code`)
        // and native DirectInput/RawInput games receive physical keys instead of VK_PACKET.
        assert_eq!(
            choose_key_injection_mode(b'w' as u32, false, false, false, false, false, qwerty),
            Some(InjectedKeyMode::Scancode(false, 0x11))
        );
        assert_eq!(
            choose_key_injection_mode(b'a' as u32, false, false, false, false, false, qwerty),
            Some(InjectedKeyMode::Scancode(false, 0x1E))
        );
        assert_eq!(
            choose_key_injection_mode(b's' as u32, false, false, false, false, false, qwerty),
            Some(InjectedKeyMode::Scancode(false, 0x1F))
        );
        assert_eq!(
            choose_key_injection_mode(b'd' as u32, false, false, false, false, false, qwerty),
            Some(InjectedKeyMode::Scancode(false, 0x20))
        );
        assert_eq!(
            choose_key_injection_mode(0x0020, false, false, false, false, false, qwerty),
            Some(InjectedKeyMode::Scancode(false, 0x39))
        );
        assert_eq!(
            choose_key_injection_mode(b'1' as u32, false, false, false, false, false, qwerty),
            Some(InjectedKeyMode::Scancode(false, 0x02))
        );

        // Sprint combos: mobile overlay holding Shift + sending lowercase 'w', AND desktop
        // holding Shift + sending uppercase 'W', BOTH emit hardware KeyW scancode 0x11.
        assert_eq!(
            choose_key_injection_mode(b'w' as u32, false, false, false, true, false, qwerty),
            Some(InjectedKeyMode::Scancode(false, 0x11))
        );
        assert_eq!(
            choose_key_injection_mode(b'W' as u32, false, false, false, true, false, qwerty),
            Some(InjectedKeyMode::Scancode(false, 0x11))
        );
        // CapsLock on host + 'W' emits hardware scancode; CapsLock + Shift + 'W' emits Unicode
        // (because XOR of CapsLock and Shift produces lowercase on host, so uppercase 'W' would
        // invert case if injected via scancode).
        assert_eq!(
            choose_key_injection_mode(b'W' as u32, false, false, false, false, true, qwerty),
            Some(InjectedKeyMode::Scancode(false, 0x11))
        );
        assert_eq!(
            choose_key_injection_mode(b'W' as u32, false, false, false, true, true, qwerty),
            Some(InjectedKeyMode::Unicode('W'))
        );
        // CapsLock on host + lowercase 'w' without Shift falls back to Unicode so CapsLock
        // doesn't corrupt typed lowercase text, while CapsLock + Shift + 'w' emits scancode.
        assert_eq!(
            choose_key_injection_mode(b'w' as u32, false, false, false, false, true, qwerty),
            Some(InjectedKeyMode::Unicode('w'))
        );
        assert_eq!(
            choose_key_injection_mode(b'w' as u32, false, false, false, true, true, qwerty),
            Some(InjectedKeyMode::Scancode(false, 0x11))
        );

        // Unshifted uppercase (mobile auto-cap / send_text without Shift) stays Unicode.
        assert_eq!(
            choose_key_injection_mode(b'W' as u32, false, false, false, false, false, qwerty),
            Some(InjectedKeyMode::Unicode('W'))
        );

        // Punctuation matches host Shift state; mismatched Shift falls back to Unicode.
        assert_eq!(
            choose_key_injection_mode(b'/' as u32, false, false, false, false, false, qwerty),
            Some(InjectedKeyMode::Scancode(false, 0x35))
        );
        assert_eq!(
            choose_key_injection_mode(b'!' as u32, false, false, false, true, false, qwerty),
            Some(InjectedKeyMode::Scancode(false, 0x02))
        );
        assert_eq!(
            choose_key_injection_mode(b'!' as u32, false, false, false, false, false, qwerty),
            Some(InjectedKeyMode::Unicode('!'))
        );

        // Non-ASCII characters & AltGr/AZERTY unshifted digits stay exact Unicode.
        assert_eq!(
            choose_key_injection_mode('é' as u32, false, false, false, false, false, qwerty),
            Some(InjectedKeyMode::Unicode('é'))
        );
        let azerty_digit = |_ch: char| {
            Some(LayoutScancodeMapping {
                extended: false,
                scancode: 0x02,
                needs_shift: true,
                needs_ctrl_or_alt: false,
            })
        };
        assert_eq!(
            choose_key_injection_mode(b'1' as u32, false, false, false, false, false, azerty_digit),
            Some(InjectedKeyMode::Unicode('1'))
        );
        let altgr_sym = |_ch: char| {
            Some(LayoutScancodeMapping {
                extended: false,
                scancode: 0x03,
                needs_shift: false,
                needs_ctrl_or_alt: true,
            })
        };
        assert_eq!(
            choose_key_injection_mode(b'@' as u32, false, false, false, false, false, altgr_sym),
            Some(InjectedKeyMode::Unicode('@'))
        );

        // Opposite-case keysym helper clears Shift-toggled releases cleanly.
        assert_eq!(opposite_ascii_letter_keysym(b'w' as u32), Some(b'W' as u32));
        assert_eq!(opposite_ascii_letter_keysym(b'W' as u32), Some(b'w' as u32));
        assert_eq!(opposite_ascii_letter_keysym(0x0020), None);
    }
}
