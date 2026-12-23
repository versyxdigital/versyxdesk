//! Non-blocking Win32 `WH_KEYBOARD_LL` engine for "Grab All Keys" mode.
//!
//! Design invariants:
//! - Lazy lifecycle: the dedicated hook thread (`GetMessageW` pump) is spawned ONLY while
//!   Keyboard Grab is enabled and torn down cleanly via `PostThreadMessageW(WM_QUIT)` +
//!   `UnhookWindowsHookEx` when disabled or on drop (0% idle overhead).
//! - Strictly lock-free callback: `LowLevelKeyboardProc` never acquires any `Mutex`, never
//!   blocks on GPUI, ignores injected keys (`LLKHF_INJECTED` / `LLKHF_LOWER_IL_INJECTED`),
//!   and checks `GetForegroundWindow()` against lock-free `AtomicIsize` armed HWND slots.
//! - Selective interception: only OS-reserved chords (`Win`, `Win+*`, `Alt+Tab`, `Alt+Esc`,
//!   `Alt+F4`, `Alt+Space`, `Ctrl+Esc`, `Ctrl+Shift+Esc`, `Apps`, `PrintScreen`) and the
//!   user's configurable Escape Chord are intercepted; normal typing passes straight through
//!   so Windows IME, dead keys, AltGr, and non-US keyboard layouts keep working natively.

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU8, AtomicU64, Ordering};
use tokio::sync::mpsc;
use versyxdesk_core::desktop::keysyms::keysym;
use versyxdesk_core::types::KeyboardGrabEscapeChord;

/// Extracts the native Win32 `HWND` (`isize`, or `0` on non-Windows) from a GPUI `Window`
/// without colliding with GPUI's inherent `Window::window_handle(&self) -> AnyWindowHandle`.
pub fn extract_win32_hwnd(window: &gpui::Window) -> isize {
    HasWindowHandle::window_handle(window)
        .ok()
        .and_then(|wh| match wh.as_raw() {
            RawWindowHandle::Win32(w) => Some(w.hwnd.get()),
            _ => None,
        })
        .unwrap_or(0)
}

#[cfg(target_os = "windows")]
mod os_cursor_hide {
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex, OnceLock};
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
    use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
    use windows::Win32::UI::WindowsAndMessaging::{
        GetCursorPos, HTCLIENT, PostMessageW, SetCursor, WM_MOUSEMOVE, WM_NCDESTROY, WM_SETCURSOR,
        WindowFromPoint,
    };

    const CURSOR_SUBCLASS_ID: usize = 0x5658_4355; // "VXCU"

    fn map() -> &'static Mutex<HashMap<isize, Arc<AtomicBool>>> {
        static MAP: OnceLock<Mutex<HashMap<isize, Arc<AtomicBool>>>> = OnceLock::new();
        MAP.get_or_init(|| Mutex::new(HashMap::new()))
    }

    fn is_cursor_over_window(hwnd: HWND) -> bool {
        let mut pt = POINT::default();
        if unsafe { GetCursorPos(&mut pt) }.is_err() {
            return false;
        }
        unsafe { WindowFromPoint(pt) == hwnd }
    }

    /// Lock-free ComCtl32 window subclass procedure: reads the per-HWND `AtomicBool` directly from
    /// `dw_ref_data` with zero mutex acquisition per Win32 message and composes cleanly with any
    /// IME/accessibility/overlay subclasses.
    unsafe extern "system" fn cursor_subclass_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        _uid_subclass: usize,
        dw_ref_data: usize,
    ) -> LRESULT {
        if msg == WM_SETCURSOR
            && ((lparam.0 & 0xFFFF) as u32) == HTCLIENT
            && dw_ref_data != 0
        {
            // SAFETY: `dw_ref_data` is an `Arc<AtomicBool>` raw pointer owned by this subclass
            // until `RemoveWindowSubclass` runs in `WM_NCDESTROY` below.
            let flag = unsafe { &*(dw_ref_data as *const AtomicBool) };
            if flag.load(Ordering::Acquire) {
                unsafe { SetCursor(None) };
                return LRESULT(1);
            }
        }
        if msg == WM_NCDESTROY {
            let key = hwnd.0 as isize;
            if let Ok(mut m) = map().lock() {
                m.remove(&key);
            }
            let res = unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
            unsafe {
                let _ = RemoveWindowSubclass(hwnd, Some(cursor_subclass_proc), CURSOR_SUBCLASS_ID);
            }
            if dw_ref_data != 0 {
                // SAFETY: Reclaims the single `Arc` clone created in `set_window_os_cursor_hidden`
                // after `RemoveWindowSubclass` guarantees this proc will never execute again.
                unsafe {
                    drop(Arc::from_raw(dw_ref_data as *const AtomicBool));
                }
            }
            return res;
        }
        unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
    }

    /// Suppresses or restores the local Windows OS hardware cursor inside the client area of
    /// `hwnd_raw` while rendering a custom remote cursor bitmap or hidden remote pointer in GPUI 0.3+.
    pub fn set_window_os_cursor_hidden(hwnd_raw: isize, hidden: bool) {
        if hwnd_raw == 0 {
            return;
        }
        let hwnd = HWND(hwnd_raw as *mut core::ffi::c_void);
        let Ok(mut guard) = map().lock() else {
            return;
        };
        if let Some(flag) = guard.get(&hwnd_raw) {
            let prev = flag.swap(hidden, Ordering::AcqRel);
            drop(guard);
            if prev != hidden && is_cursor_over_window(hwnd) {
                if hidden {
                    unsafe { SetCursor(None) };
                } else {
                    // Asynchronously nudge Windows/GPUI's `WM_SETCURSOR` handler so a stationary
                    // pointer immediately reappears without synchronous `RefCell` re-entrancy.
                    let lp = LPARAM(
                        ((HTCLIENT as isize) & 0xFFFF)
                            | (((WM_MOUSEMOVE as isize) & 0xFFFF) << 16),
                    );
                    unsafe {
                        let _ = PostMessageW(Some(hwnd), WM_SETCURSOR, WPARAM(hwnd.0 as usize), lp);
                    }
                }
            }
            return;
        }
        if !hidden {
            return;
        }
        let flag = Arc::new(AtomicBool::new(true));
        let ref_data = Arc::into_raw(Arc::clone(&flag)) as usize;
        let installed = unsafe {
            SetWindowSubclass(
                hwnd,
                Some(cursor_subclass_proc),
                CURSOR_SUBCLASS_ID,
                ref_data,
            )
            .as_bool()
        };
        if !installed {
            // SAFETY: Subclass was never installed; reclaim the leaked `Arc` clone immediately.
            unsafe {
                drop(Arc::from_raw(ref_data as *const AtomicBool));
            }
            return;
        }
        guard.insert(hwnd_raw, flag);
        drop(guard);
        if is_cursor_over_window(hwnd) {
            unsafe { SetCursor(None) };
        }
    }
}

#[cfg(target_os = "windows")]
pub use os_cursor_hide::set_window_os_cursor_hidden;

#[cfg(not(target_os = "windows"))]
pub fn set_window_os_cursor_hidden(_hwnd_raw: isize, _hidden: bool) {}

/// Maximum concurrent VersyxDesk windows that can arm keyboard grab (main window + pop-outs).
pub const MAX_GRAB_WINDOWS: usize = 8;

/// Synthetic `VK_LCONTROL` scan code emitted by Windows immediately before `VK_RMENU` on AltGr
/// keyboard layouts. Ignoring it prevents AltGr chords from falsely triggering `Ctrl+Alt+*`.
pub const WIN_ALTGR_SYNTHETIC_LCTRL_SCAN: u16 = 0x021D;

// Win32 Virtual-Key codes (kept platform-independent so the pure decision engine and its tests
// work without Win32 runtime calls).
pub const VK_BACK: u16 = 0x08;
pub const VK_TAB: u16 = 0x09;
pub const VK_RETURN: u16 = 0x0D;
pub const VK_SHIFT: u16 = 0x10;
pub const VK_CONTROL: u16 = 0x11;
pub const VK_MENU: u16 = 0x12;
pub const VK_PAUSE: u16 = 0x13;
pub const VK_CAPITAL: u16 = 0x14;
pub const VK_ESCAPE: u16 = 0x1B;
pub const VK_SPACE: u16 = 0x20;
pub const VK_PRIOR: u16 = 0x21;
pub const VK_NEXT: u16 = 0x22;
pub const VK_END: u16 = 0x23;
pub const VK_HOME: u16 = 0x24;
pub const VK_LEFT: u16 = 0x25;
pub const VK_UP: u16 = 0x26;
pub const VK_RIGHT: u16 = 0x27;
pub const VK_DOWN: u16 = 0x28;
pub const VK_SNAPSHOT: u16 = 0x2C;
pub const VK_INSERT: u16 = 0x2D;
pub const VK_DELETE: u16 = 0x2E;
pub const VK_0: u16 = 0x30;
pub const VK_9: u16 = 0x39;
pub const VK_A: u16 = 0x41;
pub const VK_G: u16 = 0x47;
pub const VK_Z: u16 = 0x5A;
pub const VK_LWIN: u16 = 0x5B;
pub const VK_RWIN: u16 = 0x5C;
pub const VK_APPS: u16 = 0x5D;
pub const VK_NUMPAD0: u16 = 0x60;
pub const VK_NUMPAD9: u16 = 0x69;
pub const VK_MULTIPLY: u16 = 0x6A;
pub const VK_ADD: u16 = 0x6B;
pub const VK_SUBTRACT: u16 = 0x6D;
pub const VK_DECIMAL: u16 = 0x6E;
pub const VK_DIVIDE: u16 = 0x6F;
pub const VK_F1: u16 = 0x70;
pub const VK_F4: u16 = 0x73;
pub const VK_F12: u16 = 0x7B;
pub const VK_F13: u16 = 0x7C;
pub const VK_F24: u16 = 0x87;
pub const VK_NUMLOCK: u16 = 0x90;
pub const VK_SCROLL: u16 = 0x91;
pub const VK_LSHIFT: u16 = 0xA0;
pub const VK_RSHIFT: u16 = 0xA1;
pub const VK_LCONTROL: u16 = 0xA2;
pub const VK_RCONTROL: u16 = 0xA3;
pub const VK_LMENU: u16 = 0xA4;
pub const VK_RMENU: u16 = 0xA5;
pub const VK_OEM_1: u16 = 0xBA; // ;:
pub const VK_OEM_PLUS: u16 = 0xBB; // =+
pub const VK_OEM_COMMA: u16 = 0xBC; // ,<
pub const VK_OEM_MINUS: u16 = 0xBD; // -_
pub const VK_OEM_PERIOD: u16 = 0xBE; // .>
pub const VK_OEM_2: u16 = 0xBF; // /?
pub const VK_OEM_3: u16 = 0xC0; // `~
pub const VK_OEM_4: u16 = 0xDB; // [{
pub const VK_OEM_5: u16 = 0xDC; // \|
pub const VK_OEM_6: u16 = 0xDD; // ]}
pub const VK_OEM_7: u16 = 0xDE; // '"

/// Physical modifier snapshot attached to intercepted key-down events so the GPUI thread can
/// ensure remote modifier state is synchronized before forwarding the target keysym.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GrabModifiers {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
}

/// Asynchronous events emitted from the lock-free `WH_KEYBOARD_LL` hook thread to GPUI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GrabEvent {
    Key {
        hwnd: isize,
        keysym: u32,
        pressed: bool,
        required_mods: GrabModifiers,
    },
    EscapeChord {
        hwnd: isize,
        chord: KeyboardGrabEscapeChord,
    },
}

/// Decision returned by [`GrabDecisionEngine::process_key`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookDecision {
    /// Let Windows and GPUI handle the keystroke normally.
    PassThrough,
    /// Swallow locally without sending anything to the remote session (e.g. escape chord key-up
    /// or suppressed Win modifier repeat).
    SwallowLocalOnly,
    /// Swallow locally and forward the resolved X11 keysym to the remote session.
    ForwardKey {
        keysym: u32,
        pressed: bool,
        required_mods: GrabModifiers,
    },
    /// Escape chord matched: swallow locally, immediately disarm grab, and notify GPUI.
    EscapeTriggered { chord: KeyboardGrabEscapeChord },
}

fn is_win_vk(vk: u16) -> bool {
    matches!(vk, VK_LWIN | VK_RWIN)
}

fn is_non_win_modifier_vk(vk: u16) -> bool {
    matches!(
        vk,
        VK_SHIFT
            | VK_LSHIFT
            | VK_RSHIFT
            | VK_CONTROL
            | VK_LCONTROL
            | VK_RCONTROL
            | VK_MENU
            | VK_LMENU
            | VK_RMENU
    )
}

/// Maps a Win32 Virtual-Key code to the X11 keysym understood by VersyxDesk's native/RDP/VNC
/// key injection pipelines (`keysym_to_rdp_scancode` & `versyxdesk-host/src/input.rs`).
pub fn vk_to_x11_keysym(vk: u16, extended: bool) -> Option<u32> {
    match vk {
        VK_LWIN => Some(keysym::WIN),
        VK_RWIN => Some(keysym::SUPER_RIGHT),
        VK_APPS => Some(keysym::MENU),
        VK_SNAPSHOT => Some(keysym::PRINT_SCREEN),
        VK_LSHIFT | VK_SHIFT => Some(keysym::SHIFT),
        VK_RSHIFT => Some(keysym::SHIFT_RIGHT),
        VK_LCONTROL | VK_CONTROL => Some(keysym::CTRL),
        VK_RCONTROL => Some(keysym::CTRL_RIGHT),
        VK_LMENU | VK_MENU => Some(keysym::ALT),
        VK_RMENU => Some(keysym::ALT_RIGHT),
        VK_BACK => Some(keysym::BACKSPACE),
        VK_TAB => Some(keysym::TAB),
        VK_RETURN => Some(if extended { 0xFF8D } else { keysym::ENTER }),
        VK_ESCAPE => Some(keysym::ESCAPE),
        VK_SPACE => Some(keysym::SPACE),
        VK_PRIOR => Some(keysym::PAGE_UP),
        VK_NEXT => Some(keysym::PAGE_DOWN),
        VK_END => Some(keysym::END),
        VK_HOME => Some(keysym::HOME),
        VK_LEFT => Some(keysym::LEFT),
        VK_UP => Some(keysym::UP),
        VK_RIGHT => Some(keysym::RIGHT),
        VK_DOWN => Some(keysym::DOWN),
        VK_INSERT => Some(keysym::INSERT),
        VK_DELETE => Some(keysym::DELETE),
        VK_PAUSE => Some(keysym::PAUSE),
        VK_CAPITAL => Some(keysym::CAPS_LOCK),
        VK_NUMLOCK => Some(keysym::NUM_LOCK),
        VK_SCROLL => Some(keysym::SCROLL_LOCK),
        VK_0..=VK_9 => Some(u32::from(vk)), // '0'..='9' (0x30..=0x39)
        VK_A..=VK_Z => Some(u32::from(vk) + 0x20), // lowercase 'a'..='z' (0x61..=0x7A)
        VK_NUMPAD0..=VK_NUMPAD9 => Some(0xFFB0 + u32::from(vk - VK_NUMPAD0)), // KP_0..KP_9
        VK_MULTIPLY => Some(0xFFAA), // KP_Multiply
        VK_ADD => Some(0xFFAB),      // KP_Add
        VK_SUBTRACT => Some(0xFFAD), // KP_Subtract
        VK_DECIMAL => Some(0xFFAE),  // KP_Decimal
        VK_DIVIDE => Some(0xFFAF),   // KP_Divide
        VK_F1..=VK_F12 => Some(keysym::F1 + u32::from(vk - VK_F1)),
        VK_F13..=VK_F24 => Some(0xFFCA + u32::from(vk - VK_F13)),
        VK_OEM_1 => Some(0x003B),      // ';'
        VK_OEM_PLUS => Some(0x003D),   // '='
        VK_OEM_COMMA => Some(0x002C),  // ','
        VK_OEM_MINUS => Some(0x002D),  // '-'
        VK_OEM_PERIOD => Some(0x002E), // '.'
        VK_OEM_2 => Some(0x002F),      // '/'
        VK_OEM_3 => Some(0x0060),      // '`'
        VK_OEM_4 => Some(0x005B),      // '['
        VK_OEM_5 => Some(0x005C),      // '\'
        VK_OEM_6 => Some(0x005D),      // ']'
        VK_OEM_7 => Some(0x0027),      // '\''
        _ => {
            let _ = extended;
            None
        }
    }
}

/// Pure, lock-free state machine owning physical key & swallowed-key tables on the hook thread.
///
/// Guarantees 1:1 key-down/key-up pairing for every swallowed VK even if grab disarms or focus
/// changes while a key (such as `LWin`) is physically held down.
pub struct GrabDecisionEngine {
    phys_down: [bool; 256],
    swallowed_remote: [Option<(u32, isize)>; 256],
    swallowed_local_only: [bool; 256],
    altgr_fake_lctrl_down: bool,
}

impl Default for GrabDecisionEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl GrabDecisionEngine {
    pub fn new() -> Self {
        Self {
            phys_down: [false; 256],
            swallowed_remote: [None; 256],
            swallowed_local_only: [false; 256],
            altgr_fake_lctrl_down: false,
        }
    }

    #[cfg(test)]
    pub fn seed_modifier_down(&mut self, vk: u16, down: bool) {
        if (vk as usize) < self.phys_down.len() {
            self.phys_down[vk as usize] = down;
        }
    }

    /// True while at least one VK is still locally swallowed awaiting its matching key-up edge.
    pub fn has_swallowed_keys(&self) -> bool {
        self.swallowed_local_only.iter().any(|&v| v)
            || self.swallowed_remote.iter().any(|v| v.is_some())
    }

    /// Clears all physical & swallowed key state and re-seeds live OS non-Win modifiers.
    /// Invoked when the VersyxDesk window regains active focus so any `LWin`/`RWin` key-up lost
    /// to UAC, Secure Desktop (`Ctrl+Alt+Del`), or an elevated Admin window can never stay latched.
    pub fn reset_and_reseed_modifiers<F: Fn(u16) -> bool>(&mut self, is_os_key_down: F) {
        self.phys_down = [false; 256];
        self.swallowed_remote = [None; 256];
        self.swallowed_local_only = [false; 256];
        self.altgr_fake_lctrl_down = false;

        let lctrl_down = is_os_key_down(VK_LCONTROL);
        let rctrl_down = is_os_key_down(VK_RCONTROL);
        let rmenu_down = is_os_key_down(VK_RMENU);
        if rmenu_down && lctrl_down && !rctrl_down {
            self.altgr_fake_lctrl_down = true;
        } else {
            self.phys_down[VK_LCONTROL as usize] = lctrl_down;
        }
        self.phys_down[VK_RCONTROL as usize] = rctrl_down;
        self.phys_down[VK_LMENU as usize] = is_os_key_down(VK_LMENU);
        self.phys_down[VK_RMENU as usize] = rmenu_down;
        self.phys_down[VK_LSHIFT as usize] = is_os_key_down(VK_LSHIFT);
        self.phys_down[VK_RSHIFT as usize] = is_os_key_down(VK_RSHIFT);
    }

    /// Reconciles non-swallowed modifier VKs against live OS key state (`GetAsyncKeyState`).
    /// Prevents stale latched modifiers after Lock Screen (`Win+L`), UAC prompts, or elevated
    /// Admin windows (where Medium-IL hooks observe key-DOWN but never receive key-UP).
    /// Keys currently in `swallowed_remote` were blocked before the OS updated async state, so
    /// `phys_down` remains authoritative for those.
    pub fn reconcile_non_swallowed_modifiers<F: Fn(u16) -> bool>(&mut self, is_os_key_down: F) {
        const MOD_VKS: [u16; 11] = [
            VK_LWIN,
            VK_RWIN,
            VK_LCONTROL,
            VK_RCONTROL,
            VK_CONTROL,
            VK_LMENU,
            VK_RMENU,
            VK_MENU,
            VK_LSHIFT,
            VK_RSHIFT,
            VK_SHIFT,
        ];
        for vk in MOD_VKS {
            let i = vk as usize;
            if self.phys_down[i] && self.swallowed_remote[i].is_none() && !is_os_key_down(vk) {
                self.phys_down[i] = false;
            }
        }
        if self.altgr_fake_lctrl_down
            && !is_os_key_down(VK_RMENU)
            && !is_os_key_down(VK_LCONTROL)
        {
            self.altgr_fake_lctrl_down = false;
        }
    }

    #[inline]
    pub fn ctrl_held(&self) -> bool {
        self.phys_down[VK_LCONTROL as usize]
            || self.phys_down[VK_RCONTROL as usize]
            || self.phys_down[VK_CONTROL as usize]
    }

    #[inline]
    pub fn alt_held(&self) -> bool {
        self.phys_down[VK_LMENU as usize]
            || (!self.altgr_fake_lctrl_down && self.phys_down[VK_RMENU as usize])
            || self.phys_down[VK_MENU as usize]
    }

    #[inline]
    pub fn shift_held(&self) -> bool {
        self.phys_down[VK_LSHIFT as usize]
            || self.phys_down[VK_RSHIFT as usize]
            || self.phys_down[VK_SHIFT as usize]
    }

    #[inline]
    pub fn win_held(&self) -> bool {
        self.phys_down[VK_LWIN as usize] || self.phys_down[VK_RWIN as usize]
    }

    fn required_mods_for_vk(&self, vk: u16) -> GrabModifiers {
        let is_win = is_win_vk(vk);
        GrabModifiers {
            ctrl: self.ctrl_held(),
            alt: self.alt_held(),
            shift: self.shift_held(),
            win: !is_win && self.win_held(),
        }
    }

    fn matches_escape_chord(&self, vk: u16, chord: KeyboardGrabEscapeChord) -> bool {
        match chord {
            KeyboardGrabEscapeChord::CtrlAltG => {
                self.ctrl_held() && self.alt_held() && vk == VK_G
            }
            KeyboardGrabEscapeChord::CtrlAltHome => {
                self.ctrl_held() && self.alt_held() && vk == VK_HOME
            }
            KeyboardGrabEscapeChord::CtrlAltF12 => {
                self.ctrl_held() && self.alt_held() && vk == VK_F12
            }
            KeyboardGrabEscapeChord::ScrollLock => vk == VK_SCROLL,
        }
    }

    /// Evaluates a single non-injected `WH_KEYBOARD_LL` event and updates internal tracking tables.
    /// Convenience wrapper using `target_hwnd = 0` for single-window tests.
    #[cfg(test)]
    pub fn process_key(
        &mut self,
        vk: u16,
        scan_code: u16,
        extended: bool,
        is_down: bool,
        is_target_armed: bool,
        escape_chord: KeyboardGrabEscapeChord,
    ) -> HookDecision {
        self.process_key_for_hwnd(vk, scan_code, extended, is_down, is_target_armed, 0, escape_chord)
            .0
    }

    /// Evaluates a single non-injected `WH_KEYBOARD_LL` event with explicit target HWND tracking,
    /// returning `(decision, route_hwnd)` so key-up releases always route back to the exact window
    /// that swallowed the originating key-down even across microsecond pre-blur focus races.
    #[allow(clippy::too_many_arguments)]
    pub fn process_key_for_hwnd(
        &mut self,
        vk: u16,
        scan_code: u16,
        extended: bool,
        is_down: bool,
        is_target_armed: bool,
        target_hwnd: isize,
        escape_chord: KeyboardGrabEscapeChord,
    ) -> (HookDecision, isize) {
        let vki = vk as usize;
        if vki >= 256 {
            return (HookDecision::PassThrough, target_hwnd);
        }

        // Windows emits a synthetic `VK_LCONTROL` with scan code `0x021D` alongside `VK_RMENU`
        // for AltGr on European keyboard layouts. Never treat it as a real `Ctrl` hold, and on
        // release also clear any startup-seeded `VK_LCONTROL` flag.
        if vk == VK_LCONTROL && scan_code == WIN_ALTGR_SYNTHETIC_LCTRL_SCAN {
            self.altgr_fake_lctrl_down = is_down;
            if !is_down {
                self.phys_down[VK_LCONTROL as usize] = false;
            }
            return (HookDecision::PassThrough, target_hwnd);
        }

        self.phys_down[vki] = is_down;

        // CRITICAL: Always complete release of any previously swallowed VK BEFORE checking
        // `is_target_armed`, so disarming mid-hold (or firing the escape chord) never leaks an
        // orphaned key-up (like `VK_LWIN`) to local Windows or leaves a remote key stuck!
        if !is_down {
            if self.swallowed_local_only[vki] {
                self.swallowed_local_only[vki] = false;
                return (HookDecision::SwallowLocalOnly, target_hwnd);
            }
            if let Some((ks, orig_hwnd)) = self.swallowed_remote[vki].take() {
                return (
                    HookDecision::ForwardKey {
                        keysym: ks,
                        pressed: false,
                        required_mods: GrabModifiers::default(),
                    },
                    orig_hwnd,
                );
            }
            return (HookDecision::PassThrough, target_hwnd);
        }

        // Key-DOWN auto-repeat handling for already-swallowed VKs
        if self.swallowed_local_only[vki] {
            return (HookDecision::SwallowLocalOnly, target_hwnd);
        }
        if let Some((ks, orig_hwnd)) = self.swallowed_remote[vki] {
            if is_win_vk(vk) || !is_target_armed {
                return (HookDecision::SwallowLocalOnly, orig_hwnd);
            }
            return (
                HookDecision::ForwardKey {
                    keysym: ks,
                    pressed: true,
                    required_mods: self.required_mods_for_vk(vk),
                },
                orig_hwnd,
            );
        }

        if !is_target_armed {
            return (HookDecision::PassThrough, target_hwnd);
        }

        // 1. Escape Chord always has top priority (even if Win is held) so users can never be trapped.
        if self.matches_escape_chord(vk, escape_chord) {
            self.swallowed_local_only[vki] = true;
            return (
                HookDecision::EscapeTriggered {
                    chord: escape_chord,
                },
                target_hwnd,
            );
        }

        // 2. Determine whether this keystroke is an OS-reserved shortcut that local Windows would
        //    otherwise steal before GPUI sees it.
        let should_intercept = match vk {
            VK_LWIN | VK_RWIN | VK_APPS | VK_SNAPSHOT => true,
            VK_TAB | VK_F4 | VK_SPACE if self.alt_held() => true,
            VK_ESCAPE if self.alt_held() || self.ctrl_held() => true,
            _ if self.win_held() && !is_non_win_modifier_vk(vk) => true,
            _ => false,
        };

        if !should_intercept {
            return (HookDecision::PassThrough, target_hwnd);
        }

        let Some(ks) = vk_to_x11_keysym(vk, extended) else {
            return (HookDecision::PassThrough, target_hwnd);
        };

        self.swallowed_remote[vki] = Some((ks, target_hwnd));
        (
            HookDecision::ForwardKey {
                keysym: ks,
                pressed: true,
                required_mods: self.required_mods_for_vk(vk),
            },
            target_hwnd,
        )
    }
}

/// Lock-free state shared between GPUI window threads and the dedicated `WH_KEYBOARD_LL` thread.
pub struct HookSharedState {
    armed_hwnds: [AtomicIsize; MAX_GRAB_WINDOWS],
    escape_chord: AtomicU8,
    swallowed_any: AtomicBool,
    drain_requested: AtomicBool,
    thread_exited: AtomicBool,
    reset_epoch: AtomicU64,
    external_focus_lost: AtomicBool,
}

impl HookSharedState {
    pub fn new(initial_chord: KeyboardGrabEscapeChord) -> Self {
        Self {
            armed_hwnds: std::array::from_fn(|_| AtomicIsize::new(0)),
            escape_chord: AtomicU8::new(initial_chord.to_u8()),
            swallowed_any: AtomicBool::new(false),
            drain_requested: AtomicBool::new(false),
            thread_exited: AtomicBool::new(true),
            reset_epoch: AtomicU64::new(0),
            external_focus_lost: AtomicBool::new(false),
        }
    }

    pub fn bump_reset_epoch(&self) {
        self.reset_epoch.fetch_add(1, Ordering::AcqRel);
    }

    pub fn note_window_deactivated_with(&self, foreground_is_current_process: bool) {
        if !foreground_is_current_process {
            self.external_focus_lost.store(true, Ordering::Release);
        }
    }

    pub fn note_window_deactivated(&self) {
        self.note_window_deactivated_with(is_foreground_in_current_process());
    }

    /// Bumps the hook reset epoch ONLY when focus previously left VersyxDesk for an external
    /// process or Secure Desktop (UAC / Lock Screen). Same-app transitions (main <-> pop-out)
    /// preserve in-flight `swallowed_remote` keys (e.g. a physically held `LWin`) so releasing
    /// `LWin` still pairs 1:1 instead of popping the local Start Menu.
    pub fn note_window_activated(&self) {
        if self.external_focus_lost.swap(false, Ordering::AcqRel) {
            self.bump_reset_epoch();
        }
    }

    pub fn set_window_armed(&self, slot: usize, hwnd: isize, armed: bool) {
        if slot < MAX_GRAB_WINDOWS {
            self.armed_hwnds[slot].store(if armed { hwnd } else { 0 }, Ordering::Release);
        }
    }

    pub fn clear_all_armed(&self) {
        for slot in &self.armed_hwnds {
            slot.store(0, Ordering::Release);
        }
    }

    pub fn is_hwnd_armed(&self, fg_hwnd: isize) -> bool {
        if fg_hwnd == 0 {
            return false;
        }
        self.armed_hwnds
            .iter()
            .any(|slot| slot.load(Ordering::Acquire) == fg_hwnd)
    }

    pub fn disarm_hwnd(&self, fg_hwnd: isize) {
        if fg_hwnd == 0 {
            return;
        }
        for slot in &self.armed_hwnds {
            let _ = slot.compare_exchange(fg_hwnd, 0, Ordering::AcqRel, Ordering::Relaxed);
        }
    }

    pub fn set_escape_chord(&self, chord: KeyboardGrabEscapeChord) {
        self.escape_chord.store(chord.to_u8(), Ordering::Release);
    }

    pub fn escape_chord(&self) -> KeyboardGrabEscapeChord {
        KeyboardGrabEscapeChord::from_u8(self.escape_chord.load(Ordering::Acquire))
    }
}

#[cfg(target_os = "windows")]
mod win_hook {
    use super::{GrabDecisionEngine, GrabEvent, HookDecision, HookSharedState};
    use std::cell::RefCell;
    use std::sync::Arc;
    use std::sync::atomic::Ordering;
    use std::sync::mpsc as std_mpsc;
    use std::thread::JoinHandle;
    use tokio::sync::mpsc;
    use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    use windows::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, DispatchMessageW, GetForegroundWindow, GetMessageW, HC_ACTION,
        KBDLLHOOKSTRUCT, LLKHF_EXTENDED, LLKHF_INJECTED, MSG, PM_NOREMOVE, PeekMessageW,
        PostThreadMessageW, SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx,
        WH_KEYBOARD_LL, WM_KEYDOWN, WM_KEYUP, WM_QUIT, WM_SYSKEYDOWN, WM_SYSKEYUP,
    };

    const LLKHF_LOWER_IL_INJECTED_BIT: u32 = 0x0000_0002;

    struct HookThreadContext {
        shared: Arc<HookSharedState>,
        event_tx: mpsc::UnboundedSender<GrabEvent>,
        engine: GrabDecisionEngine,
        last_reset_epoch: u64,
    }

    thread_local! {
        static HOOK_CTX: RefCell<Option<HookThreadContext>> = const { RefCell::new(None) };
    }

    pub struct RunningHook {
        thread_id: u32,
        handle: Option<JoinHandle<()>>,
    }

    impl RunningHook {
        pub fn start(
            shared: Arc<HookSharedState>,
            event_tx: mpsc::UnboundedSender<GrabEvent>,
        ) -> Result<Self, String> {
            let (ready_tx, ready_rx) = std_mpsc::sync_channel::<Result<u32, String>>(1);

            let handle = std::thread::Builder::new()
                .name("versyxdesk-kbd-grab".into())
                .spawn(move || {
                    // Force creation of this thread's Win32 message queue BEFORE signaling ready
                    // so `PostThreadMessageW(tid, WM_QUIT, ...)` can never race with queue init.
                    let mut msg = MSG::default();
                    unsafe {
                        let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
                    }

                    shared.drain_requested.store(false, Ordering::SeqCst);
                    shared.swallowed_any.store(false, Ordering::SeqCst);
                    shared.thread_exited.store(false, Ordering::Release);

                    let mut engine = GrabDecisionEngine::new();
                    engine.reset_and_reseed_modifiers(|vk| unsafe {
                        (GetAsyncKeyState(i32::from(vk)) as u16 & 0x8000) != 0
                    });
                    let initial_epoch = shared.reset_epoch.load(Ordering::Acquire);

                    let shared_exit = shared.clone();
                    HOOK_CTX.with(|cell| {
                        *cell.borrow_mut() = Some(HookThreadContext {
                            shared,
                            event_tx,
                            engine,
                            last_reset_epoch: initial_epoch,
                        });
                    });

                    let hook = match unsafe {
                        SetWindowsHookExW(WH_KEYBOARD_LL, Some(low_level_keyboard_proc), None, 0)
                    } {
                        Ok(h) => h,
                        Err(e) => {
                            HOOK_CTX.with(|cell| {
                                *cell.borrow_mut() = None;
                            });
                            shared_exit.thread_exited.store(true, Ordering::Release);
                            let _ = ready_tx.send(Err(format!(
                                "Failed to install WH_KEYBOARD_LL hook: {e}"
                            )));
                            return;
                        }
                    };

                    let tid = unsafe { GetCurrentThreadId() };
                    let _ = ready_tx.send(Ok(tid));

                    // Strict `> 0` check: `GetMessageW` returns 0 on WM_QUIT and -1 on error.
                    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
                        unsafe {
                            let _ = TranslateMessage(&msg);
                            DispatchMessageW(&msg);
                        }
                    }

                    unsafe {
                        let _ = UnhookWindowsHookEx(hook);
                    }
                    HOOK_CTX.with(|cell| {
                        *cell.borrow_mut() = None;
                    });
                    shared_exit.swallowed_any.store(false, Ordering::SeqCst);
                    shared_exit.thread_exited.store(true, Ordering::Release);
                })
                .map_err(|e| format!("Failed to spawn keyboard grab thread: {e}"))?;

            match ready_rx.recv() {
                Ok(Ok(thread_id)) => Ok(Self {
                    thread_id,
                    handle: Some(handle),
                }),
                Ok(Err(err)) => {
                    let _ = handle.join();
                    Err(err)
                }
                Err(_) => {
                    let _ = handle.join();
                    Err("Keyboard grab hook thread exited unexpectedly before signaling ready".into())
                }
            }
        }

        pub fn stop(&mut self) {
            if let Some(handle) = self.handle.take() {
                unsafe {
                    let _ = PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
                }
                let _ = handle.join();
            }
        }
    }

    impl Drop for RunningHook {
        fn drop(&mut self) {
            self.stop();
        }
    }

    unsafe extern "system" fn low_level_keyboard_proc(
        code: i32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if code != HC_ACTION as i32 || lparam.0 == 0 {
            return unsafe { CallNextHookEx(None, code, wparam, lparam) };
        }

        let kb = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        // Ignore all synthetic / SendInput keys so loopback host injection or accessibility tools
        // never feed back into the grab hook.
        if (kb.flags.0 & (LLKHF_INJECTED.0 | LLKHF_LOWER_IL_INJECTED_BIT)) != 0 {
            return unsafe { CallNextHookEx(None, code, wparam, lparam) };
        }

        let is_down = match wparam.0 as u32 {
            WM_KEYDOWN | WM_SYSKEYDOWN => true,
            WM_KEYUP | WM_SYSKEYUP => false,
            _ => return unsafe { CallNextHookEx(None, code, wparam, lparam) },
        };

        let vk = u16::try_from(kb.vkCode).unwrap_or(u16::MAX);
        let scan_code = (kb.scanCode & 0xFFFF) as u16;
        let extended = (kb.flags.0 & LLKHF_EXTENDED.0) != 0;
        let fg_hwnd = unsafe { GetForegroundWindow().0 as isize };

        let swallow = HOOK_CTX.with(|cell| {
            let Ok(mut guard) = cell.try_borrow_mut() else {
                return false;
            };
            let Some(ctx) = guard.as_mut() else {
                return false;
            };
            let epoch = ctx.shared.reset_epoch.load(Ordering::Acquire);
            if epoch != ctx.last_reset_epoch {
                ctx.last_reset_epoch = epoch;
                ctx.engine.reset_and_reseed_modifiers(|mod_vk| unsafe {
                    (GetAsyncKeyState(i32::from(mod_vk)) as u16 & 0x8000) != 0
                });
            }
            let is_armed = ctx.shared.is_hwnd_armed(fg_hwnd);
            if is_down && is_armed {
                // Reconcile any stale non-swallowed modifier VKs (e.g. after Lock Screen / UAC /
                // elevated windows where key-UP was not delivered to this Medium-IL hook).
                ctx.engine.reconcile_non_swallowed_modifiers(|mod_vk| unsafe {
                    (GetAsyncKeyState(i32::from(mod_vk)) as u16 & 0x8000) != 0
                });
            }
            let chord = ctx.shared.escape_chord();
            let (decision, route_hwnd) = ctx.engine.process_key_for_hwnd(
                vk, scan_code, extended, is_down, is_armed, fg_hwnd, chord,
            );
            let still_swallowed = ctx.engine.has_swallowed_keys();
            // Dekker Store-Load pair with `request_graceful_stop`: SeqCst guarantees neither side
            // can miss the other's store on x86-64 or ARM64.
            ctx.shared
                .swallowed_any
                .store(still_swallowed, Ordering::SeqCst);

            let swallow = match decision {
                HookDecision::PassThrough => false,
                HookDecision::SwallowLocalOnly => true,
                HookDecision::ForwardKey {
                    keysym,
                    pressed,
                    required_mods,
                } => {
                    let _ = ctx.event_tx.send(GrabEvent::Key {
                        hwnd: route_hwnd,
                        keysym,
                        pressed,
                        required_mods,
                    });
                    true
                }
                HookDecision::EscapeTriggered { chord } => {
                    // Disarm atomically inside the hook callback immediately so even rapid
                    // follow-up keys pass through before GPUI drains the channel.
                    ctx.shared.disarm_hwnd(route_hwnd);
                    let _ = ctx.event_tx.send(GrabEvent::EscapeChord {
                        hwnd: route_hwnd,
                        chord,
                    });
                    true
                }
            };

            if !still_swallowed && ctx.shared.drain_requested.load(Ordering::SeqCst) {
                unsafe {
                    let _ = PostThreadMessageW(GetCurrentThreadId(), WM_QUIT, WPARAM(0), LPARAM(0));
                }
            }
            swallow
        });

        if swallow {
            LRESULT(1)
        } else {
            unsafe { CallNextHookEx(None, code, wparam, lparam) }
        }
    }
}

#[cfg(not(target_os = "windows"))]
mod win_hook {
    use super::{GrabEvent, HookSharedState};
    use std::sync::Arc;
    use tokio::sync::mpsc;

    pub struct RunningHook;

    impl RunningHook {
        pub fn start(
            _shared: Arc<HookSharedState>,
            _event_tx: mpsc::UnboundedSender<GrabEvent>,
        ) -> Result<Self, String> {
            Ok(Self)
        }

        pub fn stop(&mut self) {}
    }
}

/// Returns `true` when the current OS foreground window belongs to this VersyxDesk process
/// (used to distinguish same-app main <-> pop-out switches from external app / UAC focus loss).
fn is_foreground_in_current_process() -> bool {
    #[cfg(target_os = "windows")]
    unsafe {
        use windows::Win32::System::Threading::GetCurrentProcessId;
        use windows::Win32::UI::WindowsAndMessaging::{
            GetForegroundWindow, GetWindowThreadProcessId,
        };
        let fg = GetForegroundWindow();
        if fg.0.is_null() {
            return false;
        }
        let mut pid = 0u32;
        let _ = GetWindowThreadProcessId(fg, Some(&mut pid));
        pid != 0 && pid == GetCurrentProcessId()
    }
    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

/// Lock-free handle allowing secondary pop-out windows to arm/disarm their own `WH_KEYBOARD_LL`
/// HWND slot directly without borrowing the parent `VersyxDeskWorkbench` entity.
#[derive(Clone)]
pub struct KeyboardGrabSlotHandle {
    shared: Arc<HookSharedState>,
}

impl KeyboardGrabSlotHandle {
    pub fn set_window_armed(&self, slot: usize, hwnd: isize, armed: bool) {
        self.shared.set_window_armed(slot, hwnd, armed);
    }

    pub fn note_window_deactivated(&self) {
        self.shared.note_window_deactivated();
    }

    pub fn note_window_activated(&self) {
        self.shared.note_window_activated();
    }
}

/// Manages the lazy Win32 `WH_KEYBOARD_LL` lifecycle and lock-free armed-window state.
pub struct KeyboardGrabManager {
    shared: Arc<HookSharedState>,
    event_tx: mpsc::UnboundedSender<GrabEvent>,
    running: Option<win_hook::RunningHook>,
}

impl KeyboardGrabManager {
    pub fn new(
        initial_chord: KeyboardGrabEscapeChord,
    ) -> (Self, mpsc::UnboundedReceiver<GrabEvent>) {
        let (event_tx, event_rx) = mpsc::unbounded_channel();
        let mgr = Self {
            shared: Arc::new(HookSharedState::new(initial_chord)),
            event_tx,
            running: None,
        };
        (mgr, event_rx)
    }

    pub fn slot_handle(&self) -> KeyboardGrabSlotHandle {
        KeyboardGrabSlotHandle {
            shared: self.shared.clone(),
        }
    }

    pub fn set_escape_chord(&self, chord: KeyboardGrabEscapeChord) {
        self.shared.set_escape_chord(chord);
    }

    pub fn set_window_armed(&self, slot: usize, hwnd: isize, armed: bool) {
        self.shared.set_window_armed(slot, hwnd, armed);
    }

    pub fn note_window_deactivated(&self) {
        self.shared.note_window_deactivated();
    }

    pub fn note_window_activated(&self) {
        self.shared.note_window_activated();
    }

    /// Starts or stops the background `WH_KEYBOARD_LL` hook thread to match `should_run`.
    /// When `should_run == false`, all armed slots are cleared and the hook is uninstalled cleanly.
    pub fn set_hook_running(&mut self, should_run: bool) -> Result<(), String> {
        if should_run {
            // Atomically claim any in-flight graceful drain AND join the previous hook thread
            // whenever it was draining or already exited — eliminates any TOCTOU window where an
            // already-queued `WM_QUIT` could terminate the hook after `set_hook_running(true)`.
            let was_draining = self.shared.drain_requested.swap(false, Ordering::SeqCst);
            if (was_draining || self.shared.thread_exited.load(Ordering::Acquire))
                && let Some(mut old) = self.running.take()
            {
                old.stop();
            }
            if self.running.is_none() {
                let hook = win_hook::RunningHook::start(self.shared.clone(), self.event_tx.clone())?;
                self.running = Some(hook);
            }
            Ok(())
        } else {
            self.stop();
            Ok(())
        }
    }

    /// Disarms immediately and tears down the hook cleanly:
    /// - If no keys are currently locally swallowed, unhooks immediately (0 ms).
    /// - If the user is still physically holding the Escape Chord key or `LWin`, leaves the
    ///   disarmed hook running just long enough to swallow key-repeat & key-up 1:1 and exit
    ///   automatically once drained (returns `true` so caller arms a bounded fallback timer).
    pub fn request_graceful_stop(&mut self) -> bool {
        self.shared.clear_all_armed();
        if self.running.is_none() {
            return false;
        }
        if !self.shared.swallowed_any.load(Ordering::SeqCst) {
            self.stop();
            return false;
        }
        self.shared.drain_requested.store(true, Ordering::SeqCst);
        // Dekker re-check after publishing `drain_requested` (`SeqCst` pair with hook thread).
        if !self.shared.swallowed_any.load(Ordering::SeqCst) {
            self.stop();
            return false;
        }
        true
    }

    pub fn stop(&mut self) {
        self.shared.clear_all_armed();
        self.shared.drain_requested.store(false, Ordering::SeqCst);
        if let Some(mut running) = self.running.take() {
            running.stop();
        }
    }
}

impl Drop for KeyboardGrabManager {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normal_typing_and_app_chords_pass_through_untouched() {
        let mut eng = GrabDecisionEngine::new();
        let chord = KeyboardGrabEscapeChord::CtrlAltG;

        // Regular letters, Shift+A, Ctrl+C, Tab, Enter, Escape, F11 all pass through
        assert_eq!(
            eng.process_key(VK_A, 0x1E, false, true, true, chord),
            HookDecision::PassThrough
        );
        assert_eq!(
            eng.process_key(VK_A, 0x1E, false, false, true, chord),
            HookDecision::PassThrough
        );
        assert_eq!(
            eng.process_key(VK_LCONTROL, 0x1D, false, true, true, chord),
            HookDecision::PassThrough
        );
        assert_eq!(
            eng.process_key(0x43, 0x2E, false, true, true, chord), // Ctrl+C
            HookDecision::PassThrough
        );
        assert_eq!(
            eng.process_key(0x43, 0x2E, false, false, true, chord),
            HookDecision::PassThrough
        );
        assert_eq!(
            eng.process_key(VK_LCONTROL, 0x1D, false, false, true, chord),
            HookDecision::PassThrough
        );
        assert_eq!(
            eng.process_key(VK_TAB, 0x0F, false, true, true, chord),
            HookDecision::PassThrough
        );
        assert_eq!(
            eng.process_key(VK_ESCAPE, 0x01, false, true, true, chord),
            HookDecision::PassThrough
        );
    }

    #[test]
    fn alt_tab_alt_f4_alt_space_and_ctrl_shift_esc_are_intercepted_cleanly() {
        let mut eng = GrabDecisionEngine::new();
        let chord = KeyboardGrabEscapeChord::CtrlAltG;

        // Alt down passes through; Alt+Tab swallows Tab & requires alt=true
        assert_eq!(
            eng.process_key(VK_LMENU, 0x38, false, true, true, chord),
            HookDecision::PassThrough
        );
        assert_eq!(
            eng.process_key(VK_TAB, 0x0F, false, true, true, chord),
            HookDecision::ForwardKey {
                keysym: keysym::TAB,
                pressed: true,
                required_mods: GrabModifiers {
                    ctrl: false,
                    alt: true,
                    shift: false,
                    win: false,
                },
            }
        );
        assert_eq!(
            eng.process_key(VK_TAB, 0x0F, false, false, true, chord),
            HookDecision::ForwardKey {
                keysym: keysym::TAB,
                pressed: false,
                required_mods: GrabModifiers::default(),
            }
        );

        // Alt+F4 and Alt+Space swallowed cleanly
        assert_eq!(
            eng.process_key(VK_F4, 0x3E, false, true, true, chord),
            HookDecision::ForwardKey {
                keysym: keysym::F4,
                pressed: true,
                required_mods: GrabModifiers {
                    alt: true,
                    ..Default::default()
                },
            }
        );
        assert_eq!(
            eng.process_key(VK_F4, 0x3E, false, false, true, chord),
            HookDecision::ForwardKey {
                keysym: keysym::F4,
                pressed: false,
                required_mods: GrabModifiers::default(),
            }
        );
        assert_eq!(
            eng.process_key(VK_SPACE, 0x39, false, true, true, chord),
            HookDecision::ForwardKey {
                keysym: keysym::SPACE,
                pressed: true,
                required_mods: GrabModifiers {
                    alt: true,
                    ..Default::default()
                },
            }
        );
        assert_eq!(
            eng.process_key(VK_SPACE, 0x39, false, false, true, chord),
            HookDecision::ForwardKey {
                keysym: keysym::SPACE,
                pressed: false,
                required_mods: GrabModifiers::default(),
            }
        );
        assert_eq!(
            eng.process_key(VK_LMENU, 0x38, false, false, true, chord),
            HookDecision::PassThrough
        );

        // Ctrl+Shift+Esc (Task Manager)
        assert_eq!(
            eng.process_key(VK_LCONTROL, 0x1D, false, true, true, chord),
            HookDecision::PassThrough
        );
        assert_eq!(
            eng.process_key(VK_LSHIFT, 0x2A, false, true, true, chord),
            HookDecision::PassThrough
        );
        assert_eq!(
            eng.process_key(VK_ESCAPE, 0x01, false, true, true, chord),
            HookDecision::ForwardKey {
                keysym: keysym::ESCAPE,
                pressed: true,
                required_mods: GrabModifiers {
                    ctrl: true,
                    alt: false,
                    shift: true,
                    win: false,
                },
            }
        );
        assert_eq!(
            eng.process_key(VK_ESCAPE, 0x01, false, false, true, chord),
            HookDecision::ForwardKey {
                keysym: keysym::ESCAPE,
                pressed: false,
                required_mods: GrabModifiers::default(),
            }
        );
    }

    #[test]
    fn win_combos_suppress_repeat_and_release_safely_even_if_disarmed_mid_hold() {
        let mut eng = GrabDecisionEngine::new();
        let chord = KeyboardGrabEscapeChord::CtrlAltG;

        // LWin down swallowed & forwarded as keysym::WIN
        assert_eq!(
            eng.process_key(VK_LWIN, 0x5B, true, true, true, chord),
            HookDecision::ForwardKey {
                keysym: keysym::WIN,
                pressed: true,
                required_mods: GrabModifiers::default(),
            }
        );
        // LWin key-repeat is suppressed locally without spamming remote WIN down
        assert_eq!(
            eng.process_key(VK_LWIN, 0x5B, true, true, true, chord),
            HookDecision::SwallowLocalOnly
        );
        // Shift passes through while Win is held, then S is swallowed as Win+Shift+S
        assert_eq!(
            eng.process_key(VK_LSHIFT, 0x2A, false, true, true, chord),
            HookDecision::PassThrough
        );
        assert_eq!(
            eng.process_key(0x53, 0x1F, false, true, true, chord), // 'S'
            HookDecision::ForwardKey {
                keysym: u32::from(b's'),
                pressed: true,
                required_mods: GrabModifiers {
                    ctrl: false,
                    alt: false,
                    shift: true,
                    win: true,
                },
            }
        );

        // Now simulate grab disarming MID-HOLD (window blur / disconnect):
        // Releasing S and LWin MUST still swallow local key-up and emit remote key-up!
        assert_eq!(
            eng.process_key(0x53, 0x1F, false, false, false, chord),
            HookDecision::ForwardKey {
                keysym: u32::from(b's'),
                pressed: false,
                required_mods: GrabModifiers::default(),
            }
        );
        assert_eq!(
            eng.process_key(VK_LWIN, 0x5B, true, false, false, chord),
            HookDecision::ForwardKey {
                keysym: keysym::WIN,
                pressed: false,
                required_mods: GrabModifiers::default(),
            }
        );
        // After clean release, subsequent LWin while disarmed passes through locally
        assert_eq!(
            eng.process_key(VK_LWIN, 0x5B, true, true, false, chord),
            HookDecision::PassThrough
        );
    }

    #[test]
    fn all_escape_chords_fire_swallow_repeat_and_keyup_and_beat_win_hold() {
        let cases = [
            (KeyboardGrabEscapeChord::CtrlAltG, true, true, VK_G),
            (KeyboardGrabEscapeChord::CtrlAltHome, true, true, VK_HOME),
            (KeyboardGrabEscapeChord::CtrlAltF12, true, true, VK_F12),
            (KeyboardGrabEscapeChord::ScrollLock, false, false, VK_SCROLL),
        ];

        for (chord, need_ctrl, need_alt, trigger_vk) in cases {
            let mut eng = GrabDecisionEngine::new();
            // Even if Win is currently held, Escape Chord must still fire immediately!
            assert_eq!(
                eng.process_key(VK_LWIN, 0x5B, true, true, true, chord),
                HookDecision::ForwardKey {
                    keysym: keysym::WIN,
                    pressed: true,
                    required_mods: GrabModifiers::default(),
                }
            );
            if need_ctrl {
                eng.process_key(VK_LCONTROL, 0x1D, false, true, true, chord);
            }
            if need_alt {
                eng.process_key(VK_LMENU, 0x38, false, true, true, chord);
            }
            assert_eq!(
                eng.process_key(trigger_vk, 0, false, true, true, chord),
                HookDecision::EscapeTriggered { chord }
            );
            // Auto-repeat while still held is swallowed without re-firing
            assert_eq!(
                eng.process_key(trigger_vk, 0, false, true, false, chord),
                HookDecision::SwallowLocalOnly
            );
            // Key-up after disarm is swallowed locally without sending a stray key-up to remote!
            assert_eq!(
                eng.process_key(trigger_vk, 0, false, false, false, chord),
                HookDecision::SwallowLocalOnly
            );
        }
    }

    #[test]
    fn altgr_synthetic_lctrl_never_falsely_triggers_ctrl_alt_escape_or_ctrl_esc() {
        let mut eng = GrabDecisionEngine::new();
        let chord = KeyboardGrabEscapeChord::CtrlAltG;

        // Windows AltGr sends synthetic VK_LCONTROL (scanCode 0x021D) followed by VK_RMENU
        assert_eq!(
            eng.process_key(VK_LCONTROL, WIN_ALTGR_SYNTHETIC_LCTRL_SCAN, false, true, true, chord),
            HookDecision::PassThrough
        );
        assert_eq!(
            eng.process_key(VK_RMENU, 0x38, true, true, true, chord),
            HookDecision::PassThrough
        );
        assert!(!eng.ctrl_held());
        assert!(!eng.alt_held(), "AltGr (synthetic LCtrl + RMenu) must not count as Alt");
        // Pressing G, Space (NBSP), Tab, F4, or Escape with AltGr must pass through untouched!
        assert_eq!(
            eng.process_key(VK_G, 0x22, false, true, true, chord),
            HookDecision::PassThrough
        );
        assert_eq!(
            eng.process_key(VK_SPACE, 0x39, false, true, true, chord),
            HookDecision::PassThrough
        );
        assert_eq!(
            eng.process_key(VK_TAB, 0x0F, false, true, true, chord),
            HookDecision::PassThrough
        );
        assert_eq!(
            eng.process_key(VK_F4, 0x3E, false, true, true, chord),
            HookDecision::PassThrough
        );
        assert_eq!(
            eng.process_key(VK_ESCAPE, 0x01, false, true, true, chord),
            HookDecision::PassThrough
        );
        // Releasing synthetic AltGr LCtrl + RMenu clears altgr state cleanly (including any
        // startup-seeded VK_LCONTROL bit).
        eng.seed_modifier_down(VK_LCONTROL, true);
        assert_eq!(
            eng.process_key(
                VK_LCONTROL,
                WIN_ALTGR_SYNTHETIC_LCTRL_SCAN,
                false,
                false,
                true,
                chord
            ),
            HookDecision::PassThrough
        );
        assert_eq!(
            eng.process_key(VK_RMENU, 0x38, true, false, true, chord),
            HookDecision::PassThrough
        );
        assert!(!eng.ctrl_held());
        assert!(!eng.alt_held());
    }

    #[test]
    fn reconcile_clears_stale_modifiers_from_lock_screen_or_uac_while_preserving_swallowed_win() {
        let mut eng = GrabDecisionEngine::new();
        let chord = KeyboardGrabEscapeChord::CtrlAltG;

        // 1. User pressed Win+L while unfocused (disarmed); hook observed LWin DOWN but missed UP
        //    on the Windows Lock Screen / Secure Desktop.
        assert_eq!(
            eng.process_key(VK_LWIN, 0x5B, true, true, false, chord),
            HookDecision::PassThrough
        );
        assert!(eng.win_held());
        assert!(!eng.has_swallowed_keys());

        // Reconciling when OS reports all modifiers UP must clear the stale non-swallowed LWin!
        eng.reconcile_non_swallowed_modifiers(|_| false);
        assert!(!eng.win_held());
        // Normal typing 'd' passes through instead of turning into stuck Win+D!
        assert_eq!(
            eng.process_key(0x44, 0x20, false, true, true, chord),
            HookDecision::PassThrough
        );

        // 2. Conversely, when LWin IS actively swallowed while armed, OS async state may report
        //    false because we swallowed it — reconcile MUST preserve swallowed LWin!
        assert_eq!(
            eng.process_key(VK_LWIN, 0x5B, true, true, true, chord),
            HookDecision::ForwardKey {
                keysym: keysym::WIN,
                pressed: true,
                required_mods: GrabModifiers::default(),
            }
        );
        assert!(eng.has_swallowed_keys());
        eng.reconcile_non_swallowed_modifiers(|_| false);
        assert!(
            eng.win_held(),
            "swallowed LWin must stay held until its matching key-up arrives"
        );
        assert_eq!(
            eng.process_key(VK_LWIN, 0x5B, true, false, true, chord),
            HookDecision::ForwardKey {
                keysym: keysym::WIN,
                pressed: false,
                required_mods: GrabModifiers::default(),
            }
        );
        assert!(!eng.has_swallowed_keys());

        // 3. If LWin was swallowed while armed and its physical key-up was lost to UAC / Secure
        //    Desktop, window reactivation triggers `reset_and_reseed_modifiers` which clears the
        //    latched swallowed LWin while preserving any real modifiers still held (and AltGr!).
        assert_eq!(
            eng.process_key(VK_LWIN, 0x5B, true, true, true, chord),
            HookDecision::ForwardKey {
                keysym: keysym::WIN,
                pressed: true,
                required_mods: GrabModifiers::default(),
            }
        );
        assert!(eng.win_held() && eng.has_swallowed_keys());
        eng.reset_and_reseed_modifiers(|vk| vk == VK_LCONTROL || vk == VK_RMENU);
        assert!(!eng.win_held());
        assert!(!eng.has_swallowed_keys());
        // Simultaneous LCtrl + RMenu without RCtrl is treated as AltGr, NOT real Ctrl+Alt!
        assert!(!eng.ctrl_held());
        assert!(!eng.alt_held());
        assert_eq!(
            eng.process_key(0x44, 0x20, false, true, true, chord),
            HookDecision::PassThrough
        );
    }

    #[test]
    fn graceful_drain_restart_replaces_draining_hook_cleanly() {
        let (mut mgr, _rx) = KeyboardGrabManager::new(KeyboardGrabEscapeChord::CtrlAltG);
        mgr.set_hook_running(true).expect("start hook");
        // Simulate an in-flight swallowed key so request_graceful_stop enters draining mode
        mgr.shared.swallowed_any.store(true, Ordering::SeqCst);
        assert!(mgr.request_graceful_stop());
        assert!(mgr.shared.drain_requested.load(Ordering::SeqCst));

        // Re-enabling while draining MUST cleanly join/restart instead of reusing a dying thread!
        mgr.set_hook_running(true).expect("restart hook after drain");
        assert!(!mgr.shared.drain_requested.load(Ordering::SeqCst));
        assert!(!mgr.shared.thread_exited.load(Ordering::Acquire));

        mgr.shared.bump_reset_epoch();
        assert_eq!(mgr.shared.reset_epoch.load(Ordering::Acquire), 1);

        mgr.stop();
        assert!(mgr.shared.thread_exited.load(Ordering::Acquire));
    }

    #[test]
    fn shared_hook_state_arms_and_disarms_multiple_windows_lock_free() {
        let shared = HookSharedState::new(KeyboardGrabEscapeChord::CtrlAltG);
        assert!(!shared.is_hwnd_armed(1001));
        shared.set_window_armed(0, 1001, true);
        shared.set_window_armed(1, 2002, true);
        assert!(shared.is_hwnd_armed(1001));
        assert!(shared.is_hwnd_armed(2002));
        assert!(!shared.is_hwnd_armed(3003));

        shared.disarm_hwnd(1001);
        assert!(!shared.is_hwnd_armed(1001));
        assert!(shared.is_hwnd_armed(2002));

        shared.set_escape_chord(KeyboardGrabEscapeChord::ScrollLock);
        assert_eq!(shared.escape_chord(), KeyboardGrabEscapeChord::ScrollLock);

        shared.clear_all_armed();
        assert!(!shared.is_hwnd_armed(2002));

        // Same-app window switch (main <-> pop-out) must NOT bump reset_epoch (preserving held LWin),
        // while external app / UAC focus loss MUST bump reset_epoch on reactivation!
        let ep0 = shared.reset_epoch.load(Ordering::Acquire);
        shared.note_window_deactivated_with(true);
        shared.note_window_activated();
        assert_eq!(shared.reset_epoch.load(Ordering::Acquire), ep0);

        shared.note_window_deactivated_with(false);
        shared.note_window_activated();
        assert_eq!(shared.reset_epoch.load(Ordering::Acquire), ep0 + 1);
        // Subsequent activation without another external focus loss does not double-bump
        shared.note_window_activated();
        assert_eq!(shared.reset_epoch.load(Ordering::Acquire), ep0 + 1);
    }

    #[test]
    fn swallowed_key_up_routes_back_to_originating_hwnd_across_focus_race() {
        let mut eng = GrabDecisionEngine::new();
        let chord = KeyboardGrabEscapeChord::CtrlAltG;

        let (dec_down, hwnd_down) =
            eng.process_key_for_hwnd(VK_LWIN, 0x5B, true, true, true, 1001, chord);
        assert_eq!(hwnd_down, 1001);
        assert_eq!(
            dec_down,
            HookDecision::ForwardKey {
                keysym: keysym::WIN,
                pressed: true,
                required_mods: GrabModifiers::default(),
            }
        );

        // Even if Windows switches foreground HWND to 2002 before key-UP arrives, the release
        // routes back to originating HWND 1001 so the right remote window clears its held key!
        let (dec_up, hwnd_up) =
            eng.process_key_for_hwnd(VK_LWIN, 0x5B, true, false, false, 2002, chord);
        assert_eq!(hwnd_up, 1001);
        assert_eq!(
            dec_up,
            HookDecision::ForwardKey {
                keysym: keysym::WIN,
                pressed: false,
                required_mods: GrabModifiers::default(),
            }
        );
    }

    #[test]
    fn vk_to_x11_keysym_covers_win_shortcuts_and_common_keys() {
        assert_eq!(vk_to_x11_keysym(VK_LWIN, true), Some(keysym::WIN));
        assert_eq!(vk_to_x11_keysym(VK_RWIN, true), Some(keysym::SUPER_RIGHT));
        assert_eq!(vk_to_x11_keysym(VK_APPS, true), Some(keysym::MENU));
        assert_eq!(vk_to_x11_keysym(VK_SNAPSHOT, true), Some(keysym::PRINT_SCREEN));
        assert_eq!(vk_to_x11_keysym(VK_A, false), Some(u32::from(b'a')));
        assert_eq!(vk_to_x11_keysym(VK_Z, false), Some(u32::from(b'z')));
        assert_eq!(vk_to_x11_keysym(VK_0, false), Some(u32::from(b'0')));
        assert_eq!(vk_to_x11_keysym(VK_F1, false), Some(keysym::F1));
        assert_eq!(vk_to_x11_keysym(VK_F12, false), Some(keysym::F12));
        assert_eq!(vk_to_x11_keysym(VK_F13, false), Some(0xFFCA));
        assert_eq!(vk_to_x11_keysym(VK_F24, false), Some(0xFFD5));
        assert_eq!(vk_to_x11_keysym(VK_NUMPAD0, false), Some(0xFFB0));
        assert_eq!(vk_to_x11_keysym(VK_NUMPAD9, false), Some(0xFFB9));
        assert_eq!(vk_to_x11_keysym(VK_MULTIPLY, false), Some(0xFFAA));
        assert_eq!(vk_to_x11_keysym(VK_RETURN, false), Some(keysym::ENTER));
        assert_eq!(vk_to_x11_keysym(VK_RETURN, true), Some(0xFF8D));
        assert_eq!(vk_to_x11_keysym(VK_LEFT, true), Some(keysym::LEFT));
        assert_eq!(vk_to_x11_keysym(VK_OEM_PERIOD, false), Some(u32::from(b'.')));
    }
}
