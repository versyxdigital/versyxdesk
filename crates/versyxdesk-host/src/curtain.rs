//! Zero-driver Windows Privacy Curtain overlay (`WDA_EXCLUDEFROMCAPTURE`) with optional local
//! physical mouse/keyboard suppression (`WH_KEYBOARD_LL` / `WH_MOUSE_LL`).
//!
//! Security & reliability invariants:
//! - **Fail-closed capture exclusion:** Every per-monitor blackout window calls
//!   `SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE)` and verifies the active affinity via
//!   `GetWindowDisplayAffinity`. If Windows declines or returns any other affinity, all windows
//!   are immediately destroyed before being shown and activation returns `Err` — guaranteeing DXGI
//!   never streams a black screen.
//! - **Zero idle overhead:** The Win32 message-pump thread, blackout windows, and low-level hooks
//!   exist ONLY while Privacy Curtain is active (`0.0%` idle CPU).
//! - **Injected remote input passes unhindered:** Low-level hooks ignore `LLKHF_INJECTED` /
//!   `LLKHF_LOWER_IL_INJECTED` and `LLMHF_INJECTED` / `LLMHF_LOWER_IL_INJECTED` so remote
//!   `SendInput` works seamlessly while physical local clicks/keystrokes are suppressed when
//!   `lock_local_input` is enabled.
//! - **Unconditional safety escapes:** `Ctrl+Alt+Del` (Windows kernel SAS, never swallowed) and
//!   physical `Ctrl+Alt+Esc` immediately tear down the curtain and unlock local input.
//! - **Fail-safe RAII teardown:** Dropping `HostCurtainManager` or transitioning to the Secure
//!   Desktop (`Winlogon` / UAC / Lock Screen) destroys all windows and unhooks cleanly.

use std::sync::{Arc, Mutex};
use versyxdesk_core::desktop::native_proto::PrivacyCurtainStatusPayload;
use versyxdesk_core::i18n::{self, Locale, MsgKey, ResolvedLanguage};

/// Win32 `DEFAULT_CHARSET` (`1`) so GDI font rendering supports Latin, Polish, Cyrillic, and CJK.
pub(crate) const CURTAIN_FONT_CHARSET: u8 = 1;

/// Returns the locale-appropriate Windows GDI font face for the Privacy Curtain physical overlay.
pub(crate) fn curtain_gdi_font_face(locale: Locale) -> &'static str {
    match locale {
        Locale::Ja => "Yu Gothic UI",
        Locale::ZhCn => "Microsoft YaHei UI",
        Locale::Ko => "Malgun Gothic",
        _ => "Segoe UI",
    }
}

/// Returns the localized `(title, subtitle)` text painted on the physical Privacy Curtain overlay.
pub(crate) fn curtain_overlay_strings(lang: ResolvedLanguage) -> (String, String) {
    (
        i18n::t(lang, MsgKey::HostCurtainTitle).into_owned(),
        i18n::t(lang, MsgKey::HostCurtainSubtitle).into_owned(),
    )
}

/// Win32 `LLKHF_INJECTED` flag bit (`KBDLLHOOKSTRUCT::flags`).
pub const LLKHF_INJECTED_BIT: u32 = 0x0000_0010;
/// Win32 `LLKHF_LOWER_IL_INJECTED` flag bit (`KBDLLHOOKSTRUCT::flags`).
pub const LLKHF_LOWER_IL_INJECTED_BIT: u32 = 0x0000_0002;
/// Win32 `LLMHF_INJECTED` flag bit (`MSLLHOOKSTRUCT::flags`).
pub const LLMHF_INJECTED_BIT: u32 = 0x0000_0001;
/// Win32 `LLMHF_LOWER_IL_INJECTED` flag bit (`MSLLHOOKSTRUCT::flags`).
pub const LLMHF_LOWER_IL_INJECTED_BIT: u32 = 0x0000_0002;

/// Synthetic `VK_LCONTROL` scan code emitted by Windows alongside `VK_RMENU` for AltGr.
const WIN_ALTGR_SYNTHETIC_LCTRL_SCAN: u16 = 0x021D;

pub const VK_CONTROL: u16 = 0x11;
pub const VK_MENU: u16 = 0x12;
pub const VK_ESCAPE: u16 = 0x1B;
pub const VK_DELETE: u16 = 0x2E;
pub const VK_LCONTROL: u16 = 0xA2;
pub const VK_RCONTROL: u16 = 0xA3;
pub const VK_LMENU: u16 = 0xA4;
pub const VK_RMENU: u16 = 0xA5;

/// Pure-Rust decision returned by the curtain's low-level input filter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CurtainHookDecision {
    /// Let Windows process the input normally.
    PassThrough,
    /// Suppress the physical local event without forwarding it to local apps.
    Swallow,
    /// Local user pressed `Ctrl+Alt+Esc`: swallow the Escape key and immediately tear down the
    /// Privacy Curtain + unlock local input.
    EmergencyEscape,
}

/// Lock-free state tracked exclusively on the curtain's Win32 hook thread.
///
/// Tracks `swallowed_vks` and `swallowed_mouse_buttons` so any physical key or mouse button that
/// was ALREADY held down before the curtain activated still delivers its matching up edge
/// (preventing stuck local keys/drags), while any down edge swallowed by the curtain also swallows
/// its matching up edge.
pub struct LocalInputFilterState {
    phys_down: [bool; 256],
    swallowed_vks: [bool; 256],
    swallowed_mouse_buttons: u8,
    altgr_fake_lctrl_down: bool,
    altgr_fake_lctrl_swallowed: bool,
}

impl Default for LocalInputFilterState {
    fn default() -> Self {
        Self::new()
    }
}

impl LocalInputFilterState {
    pub fn new() -> Self {
        Self {
            phys_down: [false; 256],
            swallowed_vks: [false; 256],
            swallowed_mouse_buttons: 0,
            altgr_fake_lctrl_down: false,
            altgr_fake_lctrl_swallowed: false,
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
            || self.phys_down[VK_RMENU as usize]
            || self.phys_down[VK_MENU as usize]
    }

    #[inline]
    pub fn is_altgr_fake_lctrl_down(&self) -> bool {
        self.altgr_fake_lctrl_down
    }
}

/// Classifies a `WH_KEYBOARD_LL` event against the active Privacy Curtain filter.
pub fn classify_keyboard_hook_event(
    vk: u16,
    scan_code: u16,
    flags: u32,
    is_down: bool,
    lock_local_input: bool,
    state: &mut LocalInputFilterState,
) -> CurtainHookDecision {
    // Always pass through injected (`SendInput`) remote keystrokes unhindered.
    if (flags & (LLKHF_INJECTED_BIT | LLKHF_LOWER_IL_INJECTED_BIT)) != 0 {
        return CurtainHookDecision::PassThrough;
    }

    let vki = vk as usize;
    if vki >= 256 {
        return CurtainHookDecision::PassThrough;
    }

    // Track Windows' synthetic AltGr LCTRL separately from `phys_down[VK_LCONTROL]` and
    // `swallowed_vks[VK_LCONTROL]` so European lone `AltGr+Esc` never falsely fires `Ctrl+Alt+Esc`,
    // real `Ctrl+AltGr+Esc` still works, and a pre-held physical Left Ctrl never gets its key-up
    // swallowed by a concurrent AltGr press.
    if vk == VK_LCONTROL && scan_code == WIN_ALTGR_SYNTHETIC_LCTRL_SCAN {
        state.altgr_fake_lctrl_down = is_down;
        if !is_down {
            if state.altgr_fake_lctrl_swallowed {
                state.altgr_fake_lctrl_swallowed = false;
                return CurtainHookDecision::Swallow;
            }
            return CurtainHookDecision::PassThrough;
        }
        if lock_local_input {
            state.altgr_fake_lctrl_swallowed = true;
            return CurtainHookDecision::Swallow;
        }
        return CurtainHookDecision::PassThrough;
    }

    state.phys_down[vki] = is_down;

    if !is_down {
        if state.swallowed_vks[vki] {
            state.swallowed_vks[vki] = false;
            return CurtainHookDecision::Swallow;
        }
        return CurtainHookDecision::PassThrough;
    }

    // Unconditional safety escapes:
    // 1. `Ctrl+Alt+Del` is never swallowed (Windows kernel SAS transitions to Secure Desktop).
    if state.ctrl_held() && state.alt_held() && vk == VK_DELETE {
        return CurtainHookDecision::PassThrough;
    }
    // 2. Physical `Ctrl+Alt+Esc` immediately exits Privacy Curtain & unlocks local input.
    if state.ctrl_held() && state.alt_held() && vk == VK_ESCAPE {
        state.swallowed_vks[vki] = true;
        return CurtainHookDecision::EmergencyEscape;
    }

    if lock_local_input {
        state.swallowed_vks[vki] = true;
        CurtainHookDecision::Swallow
    } else {
        CurtainHookDecision::PassThrough
    }
}

/// Mouse message button classification helper for `WH_MOUSE_LL`.
pub const WM_LBUTTONDOWN_U32: u32 = 0x0201;
pub const WM_LBUTTONUP_U32: u32 = 0x0202;
pub const WM_RBUTTONDOWN_U32: u32 = 0x0204;
pub const WM_RBUTTONUP_U32: u32 = 0x0205;
pub const WM_MBUTTONDOWN_U32: u32 = 0x0207;
pub const WM_MBUTTONUP_U32: u32 = 0x0208;
pub const WM_XBUTTONDOWN_U32: u32 = 0x020B;
pub const WM_XBUTTONUP_U32: u32 = 0x020C;

fn mouse_msg_button_bit(msg: u32, mouse_data: u32) -> Option<(u8, bool)> {
    match msg {
        WM_LBUTTONDOWN_U32 => Some((1 << 0, true)),
        WM_LBUTTONUP_U32 => Some((1 << 0, false)),
        WM_RBUTTONDOWN_U32 => Some((1 << 1, true)),
        WM_RBUTTONUP_U32 => Some((1 << 1, false)),
        WM_MBUTTONDOWN_U32 => Some((1 << 2, true)),
        WM_MBUTTONUP_U32 => Some((1 << 2, false)),
        WM_XBUTTONDOWN_U32 => {
            let xbtn = (mouse_data >> 16) & 0xFFFF;
            let bit = if xbtn == 2 { 1 << 4 } else { 1 << 3 };
            Some((bit, true))
        }
        WM_XBUTTONUP_U32 => {
            let xbtn = (mouse_data >> 16) & 0xFFFF;
            let bit = if xbtn == 2 { 1 << 4 } else { 1 << 3 };
            Some((bit, false))
        }
        _ => None,
    }
}

/// Classifies a `WH_MOUSE_LL` event while allowing any physical button ALREADY held down before
/// `lock_local_input` activated to deliver its button-up edge cleanly (no stuck drag/clicks).
pub fn classify_mouse_hook_event_stateful(
    msg: u32,
    mouse_data: u32,
    flags: u32,
    lock_local_input: bool,
    state: &mut LocalInputFilterState,
) -> CurtainHookDecision {
    // Always pass through injected (`SendInput`) remote mouse moves/clicks/scrolls.
    if (flags & (LLMHF_INJECTED_BIT | LLMHF_LOWER_IL_INJECTED_BIT)) != 0 {
        return CurtainHookDecision::PassThrough;
    }
    if let Some((bit, is_down)) = mouse_msg_button_bit(msg, mouse_data) {
        if is_down {
            if lock_local_input {
                state.swallowed_mouse_buttons |= bit;
                return CurtainHookDecision::Swallow;
            }
            return CurtainHookDecision::PassThrough;
        } else {
            if (state.swallowed_mouse_buttons & bit) != 0 {
                state.swallowed_mouse_buttons &= !bit;
                return CurtainHookDecision::Swallow;
            }
            return CurtainHookDecision::PassThrough;
        }
    }
    if lock_local_input {
        CurtainHookDecision::Swallow
    } else {
        CurtainHookDecision::PassThrough
    }
}

/// Classifies a `WH_MOUSE_LL` event against the active Privacy Curtain filter.
#[cfg(test)]
pub fn classify_mouse_hook_event(flags: u32, lock_local_input: bool) -> CurtainHookDecision {
    // Always pass through injected (`SendInput`) remote mouse moves/clicks/scrolls.
    if (flags & (LLMHF_INJECTED_BIT | LLMHF_LOWER_IL_INJECTED_BIT)) != 0 {
        return CurtainHookDecision::PassThrough;
    }
    if lock_local_input {
        CurtainHookDecision::Swallow
    } else {
        CurtainHookDecision::PassThrough
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CurtainStateSnapshot {
    pub active: bool,
    pub local_input_locked: bool,
}

type AutoExitCallback = Arc<dyn Fn(String) + Send + Sync>;

struct CurtainInner {
    active: bool,
    local_input_locked: bool,
    generation: u64,
    language: ResolvedLanguage,
    #[cfg(target_os = "windows")]
    session: Option<Arc<win_curtain::RunningCurtain>>,
}

/// Thread-safe, RAII-guarded manager for host-wide Privacy Curtain blackout overlay(s) and
/// optional local physical input suppression.
pub struct HostCurtainManager {
    /// Serializes concurrent `enable()` / `disable()` transitions outside `inner` so
    /// `RunningCurtain::start` / `stop` never overlap (NEVER acquired inside `auto_exit_cb`).
    op_lock: Mutex<()>,
    inner: Arc<Mutex<CurtainInner>>,
}

impl Default for HostCurtainManager {
    fn default() -> Self {
        Self::new()
    }
}

impl HostCurtainManager {
    pub fn new() -> Self {
        Self {
            op_lock: Mutex::new(()),
            inner: Arc::new(Mutex::new(CurtainInner {
                active: false,
                local_input_locked: false,
                generation: 0,
                language: ResolvedLanguage::ENGLISH,
                #[cfg(target_os = "windows")]
                session: None,
            })),
        }
    }

    /// Updates the Privacy Curtain's active display language and posts a non-blocking repaint
    /// command to any live overlay thread so changing Host Card language immediately updates the
    /// physical blackout screen.
    pub fn set_language(&self, language: ResolvedLanguage) {
        let active_session = {
            let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if g.language == language {
                return;
            }
            g.language = language;
            #[cfg(target_os = "windows")]
            {
                if g.active {
                    g.session.clone()
                } else {
                    None
                }
            }
            #[cfg(not(target_os = "windows"))]
            {
                None::<()>
            }
        };
        #[cfg(target_os = "windows")]
        if let Some(session) = active_session {
            session.post_set_language(language);
        }
        #[cfg(not(target_os = "windows"))]
        let _ = active_session;
    }

    pub fn snapshot(&self) -> CurtainStateSnapshot {
        let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        CurtainStateSnapshot {
            active: g.active,
            local_input_locked: g.active && g.local_input_locked,
        }
    }

    pub fn build_status_payload(
        &self,
        allowed: bool,
        message: Option<String>,
        error: Option<String>,
    ) -> PrivacyCurtainStatusPayload {
        let snap = self.snapshot();
        PrivacyCurtainStatusPayload {
            active: snap.active,
            local_input_locked: snap.local_input_locked,
            allowed,
            message,
            error,
        }
        .sanitized()
    }

    /// Enables Privacy Curtain Mode (or updates `lock_local_input` live without flicker if already
    /// active). Calls `on_auto_exit(reason)` if Windows transitions to Secure Desktop or the local
    /// user presses `Ctrl+Alt+Esc`.
    pub fn enable(
        &self,
        lock_local_input: bool,
        on_auto_exit: AutoExitCallback,
    ) -> Result<CurtainStateSnapshot, String> {
        #[cfg(target_os = "windows")]
        {
            let _op = self.op_lock.lock().unwrap_or_else(|e| e.into_inner());
            if crate::desktop_switch::is_input_desktop_secure() {
                return Err(
                    "Privacy Curtain cannot be enabled while the Secure Desktop (UAC or Lock Screen) is active."
                        .into(),
                );
            }

            // Fast path: if already running, update `lock_local_input` in place without flicker
            // (always calling into the curtain thread OUTSIDE `self.inner`'s mutex so an async
            // `on_auto_exit` callback can never deadlock against `set_lock_local_input`).
            let existing = {
                let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                if g.active
                    && let Some(ref session) = g.session
                    && session.is_alive()
                {
                    Some((session.clone(), g.generation, g.local_input_locked))
                } else {
                    None
                }
            };
            if let Some((session, expected_gen, cur_locked)) = existing {
                if cur_locked != lock_local_input {
                    match session.set_lock_local_input(lock_local_input) {
                        Ok(()) => {
                            let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                            if g.generation == expected_gen && g.active {
                                g.local_input_locked = lock_local_input;
                                return Ok(CurtainStateSnapshot {
                                    active: true,
                                    local_input_locked: lock_local_input,
                                });
                            }
                            return Ok(CurtainStateSnapshot {
                                active: g.active,
                                local_input_locked: g.active && g.local_input_locked,
                            });
                        }
                        Err(err) if session.is_alive() => return Err(err),
                        Err(_) => {
                            // Existing curtain thread exited concurrently; fall through to start fresh.
                        }
                    }
                } else if session.is_alive() {
                    return Ok(CurtainStateSnapshot {
                        active: true,
                        local_input_locked: cur_locked,
                    });
                }
            }

            // Clean up any stale exited handle outside the lock before launching a new curtain.
            let (stale_session, expected_gen, initial_language) = {
                let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                g.active = false;
                g.local_input_locked = false;
                g.generation = g.generation.wrapping_add(1);
                (g.session.take(), g.generation, g.language)
            };
            if let Some(old) = stale_session {
                old.stop();
            }

            let inner_cb = self.inner.clone();
            let auto_exit_cb: AutoExitCallback = Arc::new(move |reason: String| {
                let (should_fire, _exited_session) = {
                    let mut g = inner_cb.lock().unwrap_or_else(|e| e.into_inner());
                    if g.generation == expected_gen && g.active {
                        g.active = false;
                        g.local_input_locked = false;
                        // Drop the exited `RunningCurtain` Arc outside the lock (does NOT join
                        // its own thread).
                        (true, g.session.take())
                    } else {
                        (false, None)
                    }
                };
                if should_fire {
                    on_auto_exit(reason);
                }
            });

            let started = Arc::new(win_curtain::RunningCurtain::start(
                lock_local_input,
                initial_language,
                auto_exit_cb,
            )?);

            let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if g.generation != expected_gen {
                // Another caller disabled or re-enabled concurrently while we were starting.
                drop(g);
                started.stop();
                let snap = self.snapshot();
                return Ok(snap);
            }
            let latest_lang = g.language;
            g.active = true;
            g.local_input_locked = lock_local_input;
            g.session = Some(started.clone());
            drop(g);
            if latest_lang != initial_language {
                started.post_set_language(latest_lang);
            }
            Ok(CurtainStateSnapshot {
                active: true,
                local_input_locked: lock_local_input,
            })
        }

        #[cfg(not(target_os = "windows"))]
        {
            let _ = (lock_local_input, on_auto_exit);
            Err("Privacy Curtain Mode is only supported on Windows hosts.".into())
        }
    }

    /// Non-blocking stop signal for shutdown paths (`SharedHostState::request_shutdown`) called
    /// from GPUI UI or Tokio async threads where joining the Win32 curtain thread would block.
    /// The blocking `disable()` during final shutdown / Drop joins the thread cleanly.
    pub fn signal_stop(&self) {
        #[cfg(target_os = "windows")]
        {
            let session = {
                let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                g.active = false;
                g.local_input_locked = false;
                g.generation = g.generation.wrapping_add(1);
                g.session.clone()
            };
            if let Some(s) = session {
                s.signal_stop_nonblocking();
            }
        }
        #[cfg(not(target_os = "windows"))]
        {
            let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            g.active = false;
            g.local_input_locked = false;
        }
    }

    /// Disables Privacy Curtain Mode cleanly, destroying all blackout windows and unhooking local
    /// input outside the internal mutex (zero deadlock risk). Returns `true` if the curtain was
    /// active prior to this call.
    pub fn disable(&self) -> bool {
        #[cfg(target_os = "windows")]
        {
            let _op = self.op_lock.lock().unwrap_or_else(|e| e.into_inner());
            let (was_active, prev_session) = {
                let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                let was = g.active;
                g.active = false;
                g.local_input_locked = false;
                g.generation = g.generation.wrapping_add(1);
                (was, g.session.take())
            };
            if let Some(session) = prev_session {
                session.stop();
            }
            was_active
        }

        #[cfg(not(target_os = "windows"))]
        {
            let _op = self.op_lock.lock().unwrap_or_else(|e| e.into_inner());
            let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            let was = g.active;
            g.active = false;
            g.local_input_locked = false;
            was
        }
    }

    /// Notifies an active Privacy Curtain overlay thread to re-enumerate monitor rectangles after
    /// a display resolution/DPI or topology change.
    pub fn sync_geometry(&self) {
        #[cfg(target_os = "windows")]
        {
            let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if g.active
                && let Some(ref session) = g.session
            {
                session.post_sync_geometry();
            }
        }
    }
}

impl Drop for HostCurtainManager {
    fn drop(&mut self) {
        let _ = self.disable();
    }
}

#[cfg(target_os = "windows")]
mod win_curtain {
    use super::{
        AutoExitCallback, CURTAIN_FONT_CHARSET, CurtainHookDecision, LLKHF_INJECTED_BIT,
        LLKHF_LOWER_IL_INJECTED_BIT, LocalInputFilterState, VK_ESCAPE, VK_LCONTROL, VK_LMENU,
        VK_RCONTROL, VK_RMENU, classify_keyboard_hook_event, classify_mouse_hook_event_stateful,
        curtain_gdi_font_face, curtain_overlay_strings,
    };
    use std::cell::RefCell;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc as std_mpsc;
    use std::thread::JoinHandle;
    use versyxdesk_core::i18n::{Locale, ResolvedLanguage};
    use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows::Win32::Graphics::Gdi::{
        BeginPaint, CreateFontW, CreateSolidBrush, DT_CALCRECT, DT_CENTER, DT_NOPREFIX,
        DT_WORDBREAK, DeleteObject, DrawTextW, EndPaint, EnumDisplayMonitors, FONT_CHARSET,
        FONT_CLIP_PRECISION, FONT_OUTPUT_PRECISION, FONT_QUALITY, FW_NORMAL, FW_SEMIBOLD,
        FillRect, GetMonitorInfoW, HBRUSH, HDC, HFONT, HMONITOR, InvalidateRect, MONITORINFO,
        PAINTSTRUCT, SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    use windows::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
        GetMessageW, GetWindowDisplayAffinity, HC_ACTION, HHOOK, HWND_TOPMOST, KBDLLHOOKSTRUCT,
        KillTimer, LWA_ALPHA, MSG, MSLLHOOKSTRUCT, PM_NOREMOVE, PM_REMOVE, PeekMessageW,
        PostQuitMessage, PostThreadMessageW, RegisterClassW, SW_SHOWNOACTIVATE, SWP_NOACTIVATE,
        SWP_NOMOVE, SWP_NOSIZE, SetLayeredWindowAttributes, SetTimer, SetWindowDisplayAffinity,
        SetWindowPos, SetWindowsHookExW, ShowWindow, TranslateMessage, UnhookWindowsHookEx,
        WDA_EXCLUDEFROMCAPTURE, WH_KEYBOARD_LL, WH_MOUSE_LL, WM_APP, WM_DISPLAYCHANGE,
        WM_ERASEBKGND, WM_KEYDOWN, WM_KEYUP, WM_PAINT, WM_QUIT, WM_SYSKEYDOWN, WM_SYSKEYUP,
        WM_TIMER, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
        WS_EX_TRANSPARENT, WS_POPUP,
    };
    use windows::core::{BOOL, PCWSTR, w};

    const CURTAIN_CLASS_NAME: PCWSTR = w!("VersyxDeskPrivacyCurtainClass");
    const TIMER_WATCHDOG_ID: usize = 1;
    const WATCHDOG_INTERVAL_MS: u32 = 250;
    const WM_CURTAIN_SYNC_GEOMETRY: u32 = WM_APP + 101;
    const WM_CURTAIN_CMD: u32 = WM_APP + 102;

    enum CurtainCmd {
        SetLock {
            lock_local_input: bool,
            reply: std_mpsc::SyncSender<Result<(), String>>,
        },
        SetLanguage(ResolvedLanguage),
    }

    struct CurtainThreadState {
        windows: Vec<HWND>,
        kbd_hook: Option<HHOOK>,
        mouse_hook: Option<HHOOK>,
        lock_local_input: bool,
        language: ResolvedLanguage,
        filter: LocalInputFilterState,
        exit_reason: Option<String>,
        hinst: HINSTANCE,
        stop_requested: Arc<AtomicBool>,
        bg_brush: HBRUSH,
        title_font: HFONT,
        sub_font: HFONT,
    }

    fn create_curtain_fonts(locale: Locale) -> (HFONT, HFONT) {
        let face_w: Vec<u16> = curtain_gdi_font_face(locale)
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let face_ptr = PCWSTR(face_w.as_ptr());
        let title_font = unsafe {
            CreateFontW(
                -22,
                0,
                0,
                0,
                FW_SEMIBOLD.0 as i32,
                0,
                0,
                0,
                FONT_CHARSET(CURTAIN_FONT_CHARSET),
                FONT_OUTPUT_PRECISION(0),
                FONT_CLIP_PRECISION(0),
                FONT_QUALITY(5), // CLEARTYPE_QUALITY
                0,
                face_ptr,
            )
        };
        let sub_font = unsafe {
            CreateFontW(
                -14,
                0,
                0,
                0,
                FW_NORMAL.0 as i32,
                0,
                0,
                0,
                FONT_CHARSET(CURTAIN_FONT_CHARSET),
                FONT_OUTPUT_PRECISION(0),
                FONT_CLIP_PRECISION(0),
                FONT_QUALITY(5),
                0,
                face_ptr,
            )
        };
        (title_font, sub_font)
    }

    thread_local! {
        static CURTAIN_TLS: RefCell<Option<CurtainThreadState>> = const { RefCell::new(None) };
    }

    pub struct RunningCurtain {
        thread_id: u32,
        alive: Arc<AtomicBool>,
        stop_requested: Arc<AtomicBool>,
        cmd_tx: std::sync::Mutex<std_mpsc::Sender<CurtainCmd>>,
        handle: std::sync::Mutex<Option<JoinHandle<()>>>,
    }

    impl RunningCurtain {
        pub fn start(
            lock_local_input: bool,
            initial_language: ResolvedLanguage,
            on_auto_exit: AutoExitCallback,
        ) -> Result<Self, String> {
            let (ready_tx, ready_rx) = std_mpsc::sync_channel::<Result<u32, String>>(1);
            let (cmd_tx, cmd_rx) = std_mpsc::channel::<CurtainCmd>();
            let alive = Arc::new(AtomicBool::new(true));
            let alive_bg = alive.clone();
            let stop_requested = Arc::new(AtomicBool::new(false));
            let stop_bg = stop_requested.clone();

            let handle = std::thread::Builder::new()
                .name("versyxdesk-host-curtain".into())
                .spawn(move || {
                    run_curtain_thread(
                        lock_local_input,
                        initial_language,
                        cmd_rx,
                        ready_tx,
                        alive_bg,
                        stop_bg,
                        on_auto_exit,
                    );
                })
                .map_err(|e| format!("Failed spawning Privacy Curtain thread: {e}"))?;

            match ready_rx.recv() {
                Ok(Ok(thread_id)) => Ok(Self {
                    thread_id,
                    alive,
                    stop_requested,
                    cmd_tx: std::sync::Mutex::new(cmd_tx),
                    handle: std::sync::Mutex::new(Some(handle)),
                }),
                Ok(Err(err)) => {
                    let _ = handle.join();
                    Err(err)
                }
                Err(_) => {
                    let _ = handle.join();
                    Err("Privacy Curtain thread exited unexpectedly before signaling ready.".into())
                }
            }
        }

        pub fn is_alive(&self) -> bool {
            self.alive.load(Ordering::Acquire)
        }

        pub fn set_lock_local_input(&self, lock_local_input: bool) -> Result<(), String> {
            if !self.is_alive() {
                return Err("Privacy Curtain thread is no longer active.".into());
            }
            let (reply_tx, reply_rx) = std_mpsc::sync_channel::<Result<(), String>>(1);
            self.cmd_tx
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .send(CurtainCmd::SetLock {
                    lock_local_input,
                    reply: reply_tx,
                })
                .map_err(|_| "Privacy Curtain thread command channel closed.".to_string())?;
            unsafe {
                PostThreadMessageW(self.thread_id, WM_CURTAIN_CMD, WPARAM(0), LPARAM(0))
            }
            .map_err(|e| format!("Failed waking Privacy Curtain thread: {e}"))?;
            reply_rx
                .recv_timeout(std::time::Duration::from_secs(2))
                .map_err(|_| "Timed out updating Privacy Curtain input lock.".to_string())?
        }

        pub fn post_set_language(&self, language: ResolvedLanguage) {
            if !self.is_alive() {
                return;
            }
            if self
                .cmd_tx
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .send(CurtainCmd::SetLanguage(language))
                .is_ok()
            {
                unsafe {
                    let _ = PostThreadMessageW(
                        self.thread_id,
                        WM_CURTAIN_CMD,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            }
        }

        pub fn post_sync_geometry(&self) {
            if self.is_alive() {
                unsafe {
                    let _ = PostThreadMessageW(
                        self.thread_id,
                        WM_CURTAIN_SYNC_GEOMETRY,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            }
        }

        pub fn signal_stop_nonblocking(&self) {
            self.stop_requested.store(true, Ordering::Release);
            if self.is_alive() {
                unsafe {
                    let _ = PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
                }
            }
        }

        pub fn stop(&self) {
            self.stop_requested.store(true, Ordering::Release);
            let handle = self.handle.lock().unwrap_or_else(|e| e.into_inner()).take();
            if let Some(handle) = handle {
                unsafe {
                    let _ = PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
                }
                let _ = handle.join();
            }
        }
    }

    fn enumerate_monitor_rects() -> Vec<RECT> {
        unsafe extern "system" fn enum_proc(
            hmon: HMONITOR,
            _hdc: HDC,
            _rect: *mut RECT,
            lparam: LPARAM,
        ) -> BOOL {
            let rects = unsafe { &mut *(lparam.0 as *mut Vec<RECT>) };
            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if unsafe { GetMonitorInfoW(hmon, &mut mi) }.as_bool() {
                let r = mi.rcMonitor;
                if r.right > r.left && r.bottom > r.top {
                    rects.push(r);
                }
            }
            BOOL(1)
        }

        let mut rects: Vec<RECT> = Vec::new();
        unsafe {
            let _ = EnumDisplayMonitors(
                None,
                None,
                Some(enum_proc),
                LPARAM(&mut rects as *mut Vec<RECT> as isize),
            );
        }
        rects
    }

    fn create_verified_curtain_window(hinst: HINSTANCE, rect: RECT) -> Result<HWND, String> {
        let w = (rect.right - rect.left).max(1);
        let h = (rect.bottom - rect.top).max(1);
        let ex_style = WS_EX_TOPMOST
            | WS_EX_TOOLWINDOW
            | WS_EX_LAYERED
            | WS_EX_TRANSPARENT
            | WS_EX_NOACTIVATE;

        let hwnd = unsafe {
            CreateWindowExW(
                ex_style,
                CURTAIN_CLASS_NAME,
                w!("VersyxDesk Privacy Curtain"),
                WS_POPUP,
                rect.left,
                rect.top,
                w,
                h,
                None,
                None,
                Some(hinst),
                None,
            )
        }
        .map_err(|e| format!("CreateWindowExW(Privacy Curtain) failed: {e}"))?;

        if let Err(err) = unsafe { SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA) } {
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            return Err(format!("SetLayeredWindowAttributes failed: {err}"));
        }

        // CRITICAL FAIL-CLOSED INVARIANT: Verify `WDA_EXCLUDEFROMCAPTURE` BEFORE showing window!
        if let Err(err) = unsafe { SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) } {
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            return Err(format!(
                "Windows refused WDA_EXCLUDEFROMCAPTURE (requires Windows 10 2004+ / Windows 11 with DWM): {err}"
            ));
        }

        let mut actual_affinity: u32 = 0;
        let verify_ok = unsafe { GetWindowDisplayAffinity(hwnd, &mut actual_affinity) }.is_ok()
            && actual_affinity == WDA_EXCLUDEFROMCAPTURE.0;
        if !verify_ok {
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            return Err(format!(
                "Fail-closed: GetWindowDisplayAffinity returned 0x{actual_affinity:X} instead of WDA_EXCLUDEFROMCAPTURE (0x{:X}).",
                WDA_EXCLUDEFROMCAPTURE.0
            ));
        }

        Ok(hwnd)
    }

    fn destroy_windows(windows: &mut Vec<HWND>) {
        for (idx, hwnd) in windows.drain(..).enumerate() {
            unsafe {
                if idx == 0 {
                    let _ = KillTimer(Some(hwnd), TIMER_WATCHDOG_ID);
                }
                let _ = DestroyWindow(hwnd);
            }
        }
    }

    fn create_all_monitor_windows(hinst: HINSTANCE) -> Result<Vec<HWND>, String> {
        let rects = enumerate_monitor_rects();
        if rects.is_empty() {
            return Err("No active Windows displays found to cover with Privacy Curtain.".into());
        }
        let mut created = Vec::with_capacity(rects.len());
        for rect in rects {
            match create_verified_curtain_window(hinst, rect) {
                Ok(hwnd) => created.push(hwnd),
                Err(err) => {
                    destroy_windows(&mut created);
                    return Err(err);
                }
            }
        }
        for &hwnd in &created {
            unsafe {
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                let _ = SetWindowPos(
                    hwnd,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
        }
        if let Some(&primary) = created.first() {
            unsafe {
                let _ = SetTimer(Some(primary), TIMER_WATCHDOG_ID, WATCHDOG_INTERVAL_MS, None);
            }
        }
        Ok(created)
    }

    fn rebuild_curtain_windows_in_tls() -> Result<(), String> {
        // Extract `hinst` under a brief borrow, then create/destroy Win32 windows strictly OUTSIDE
        // the `CURTAIN_TLS` `RefCell` borrow so synchronous WndProc or LL-hook callbacks never hit
        // borrow contention.
        let hinst = CURTAIN_TLS.with(|cell| cell.borrow().as_ref().map(|st| st.hinst));
        let Some(hinst) = hinst else {
            return Ok(());
        };
        let new_windows = create_all_monitor_windows(hinst)?;
        let mut old_windows = CURTAIN_TLS.with(|cell| {
            let mut guard = cell.borrow_mut();
            if let Some(st) = guard.as_mut() {
                std::mem::replace(&mut st.windows, new_windows)
            } else {
                new_windows
            }
        });
        destroy_windows(&mut old_windows);
        Ok(())
    }

    fn trigger_emergency_exit(reason: impl Into<String>) {
        let reason_str = reason.into();
        CURTAIN_TLS.with(|cell| {
            if let Ok(mut guard) = cell.try_borrow_mut()
                && let Some(st) = guard.as_mut()
                && st.exit_reason.is_none()
            {
                st.exit_reason = Some(reason_str);
            }
        });
        unsafe {
            PostQuitMessage(0);
        }
    }

    fn update_mouse_hook_for_lock(lock_local_input: bool) -> Result<(), String> {
        CURTAIN_TLS.with(|cell| {
            let mut guard = cell
                .try_borrow_mut()
                .map_err(|_| "Privacy Curtain state temporarily busy.".to_string())?;
            let Some(st) = guard.as_mut() else {
                return Err("Privacy Curtain state is not initialized.".to_string());
            };
            if lock_local_input {
                if st.mouse_hook.is_none() {
                    let h = unsafe {
                        SetWindowsHookExW(WH_MOUSE_LL, Some(curtain_mouse_proc), None, 0)
                    }
                    .map_err(|err| {
                        format!("Failed installing WH_MOUSE_LL hook for Privacy Curtain: {err}")
                    })?;
                    st.mouse_hook = Some(h);
                }
                st.lock_local_input = true;
            } else {
                st.lock_local_input = false;
                if let Some(h) = st.mouse_hook.take() {
                    unsafe {
                        let _ = UnhookWindowsHookEx(h);
                    }
                }
            }
            Ok(())
        })
    }

    fn update_language_and_repaint(new_lang: ResolvedLanguage) {
        let hwnds: Vec<HWND> = CURTAIN_TLS.with(|cell| {
            let Ok(mut guard) = cell.try_borrow_mut() else {
                return Vec::new();
            };
            let Some(st) = guard.as_mut() else {
                return Vec::new();
            };
            if st.language == new_lang {
                return Vec::new();
            }
            let prev_face = curtain_gdi_font_face(st.language.locale);
            let next_face = curtain_gdi_font_face(new_lang.locale);
            st.language = new_lang;
            if prev_face != next_face {
                let (new_title, new_sub) = create_curtain_fonts(new_lang.locale);
                let old_title = std::mem::replace(&mut st.title_font, new_title);
                let old_sub = std::mem::replace(&mut st.sub_font, new_sub);
                unsafe {
                    if !old_title.0.is_null() {
                        let _ = DeleteObject(old_title.into());
                    }
                    if !old_sub.0.is_null() {
                        let _ = DeleteObject(old_sub.into());
                    }
                }
            }
            st.windows.clone()
        });
        for hwnd in hwnds {
            unsafe {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
        }
    }

    fn run_curtain_thread(
        lock_local_input: bool,
        initial_language: ResolvedLanguage,
        cmd_rx: std_mpsc::Receiver<CurtainCmd>,
        ready_tx: std_mpsc::SyncSender<Result<u32, String>>,
        alive: Arc<AtomicBool>,
        stop_requested: Arc<AtomicBool>,
        on_auto_exit: AutoExitCallback,
    ) {
        // In SYSTEM service Session-1 worker mode, explicitly attach this fresh OS thread to the
        // active interactive desktop BEFORE creating any Win32 windows or hooks, and fail CLOSED
        // whenever the active desktop is Secure (`Winlogon` / `Screen-saver` / unreadable).
        if crate::desktop_switch::is_input_desktop_secure() {
            alive.store(false, Ordering::Release);
            let _ = ready_tx.send(Err(
                "Privacy Curtain cannot be enabled while the Secure Desktop (UAC or Lock Screen) is active."
                    .into(),
            ));
            return;
        }
        let mut desktop_tracker = crate::desktop_switch::InputDesktopTracker::new();
        match desktop_tracker.sync_to_input_desktop() {
            Ok(_) if desktop_tracker.current_desktop_name().eq_ignore_ascii_case("Default") => {}
            Ok(_) => {
                alive.store(false, Ordering::Release);
                let _ = ready_tx.send(Err(
                    "Privacy Curtain cannot be enabled while the Secure Desktop (UAC or Lock Screen) is active."
                        .into(),
                ));
                return;
            }
            Err(err) => {
                alive.store(false, Ordering::Release);
                let _ = ready_tx.send(Err(format!(
                    "Privacy Curtain cannot attach to the interactive desktop (fail-closed): {err}"
                )));
                return;
            }
        }

        // Ensure thread message queue exists BEFORE signaling ready so PostThreadMessageW never races.
        let mut msg = MSG::default();
        unsafe {
            let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
        }

        let hinst: HINSTANCE = match unsafe { GetModuleHandleW(PCWSTR::null()) } {
            Ok(h) => h.into(),
            Err(err) => {
                alive.store(false, Ordering::Release);
                let _ = ready_tx.send(Err(format!("GetModuleHandleW failed: {err}")));
                return;
            }
        };

        let wc = WNDCLASSW {
            lpfnWndProc: Some(curtain_wnd_proc),
            hInstance: hinst,
            lpszClassName: CURTAIN_CLASS_NAME,
            ..Default::default()
        };
        unsafe {
            let _ = RegisterClassW(&wc);
        }

        let windows = match create_all_monitor_windows(hinst) {
            Ok(w) => w,
            Err(err) => {
                alive.store(false, Ordering::Release);
                let _ = ready_tx.send(Err(err));
                return;
            }
        };

        // Always install `WH_KEYBOARD_LL` while the curtain is active so physical `Ctrl+Alt+Esc`
        // can unconditionally exit the curtain; install `WH_MOUSE_LL` only when `lock_local_input`.
        let kbd_hook = match unsafe {
            SetWindowsHookExW(WH_KEYBOARD_LL, Some(curtain_keyboard_proc), None, 0)
        } {
            Ok(h) => Some(h),
            Err(err) => {
                let mut ws = windows;
                destroy_windows(&mut ws);
                alive.store(false, Ordering::Release);
                let _ = ready_tx.send(Err(format!(
                    "Failed installing Privacy Curtain keyboard escape hook: {err}"
                )));
                return;
            }
        };

        let mouse_hook = if lock_local_input {
            match unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(curtain_mouse_proc), None, 0) } {
                Ok(h) => Some(h),
                Err(err) => {
                    if let Some(kh) = kbd_hook {
                        unsafe {
                            let _ = UnhookWindowsHookEx(kh);
                        }
                    }
                    let mut ws = windows;
                    destroy_windows(&mut ws);
                    alive.store(false, Ordering::Release);
                    let _ = ready_tx.send(Err(format!(
                        "Failed installing Privacy Curtain mouse lock hook: {err}"
                    )));
                    return;
                }
            }
        } else {
            None
        };

        // Cache GDI brush & locale-appropriate Unicode fonts (`DEFAULT_CHARSET`) once for the
        // lifetime of the curtain thread (zero per-WM_PAINT GDI object churn).
        let bg_brush = unsafe { CreateSolidBrush(COLORREF(0x000B_0909)) }; // #09090B (BGR)
        let (title_font, sub_font) = create_curtain_fonts(initial_language.locale);

        CURTAIN_TLS.with(|cell| {
            *cell.borrow_mut() = Some(CurtainThreadState {
                windows,
                kbd_hook,
                mouse_hook,
                lock_local_input,
                language: initial_language,
                filter: LocalInputFilterState::new(),
                exit_reason: None,
                hinst,
                stop_requested,
                bg_brush,
                title_font,
                sub_font,
            });
        });

        let tid = unsafe { GetCurrentThreadId() };
        let _ = ready_tx.send(Ok(tid));

        while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
            if msg.hwnd.0.is_null() {
                match msg.message {
                    WM_CURTAIN_SYNC_GEOMETRY => {
                        // Coalesce burst `WM_DISPLAYCHANGE` + explicit `sync_geometry()` messages
                        // so multi-monitor topology changes only rebuild curtain windows once.
                        let mut dup = MSG::default();
                        while unsafe {
                            PeekMessageW(
                                &mut dup,
                                None,
                                WM_CURTAIN_SYNC_GEOMETRY,
                                WM_CURTAIN_SYNC_GEOMETRY,
                                PM_REMOVE,
                            )
                        }
                        .as_bool()
                        {}
                        if let Err(err) = rebuild_curtain_windows_in_tls() {
                            tracing::warn!(
                                "Privacy Curtain failed fail-closed display re-sync: {err}"
                            );
                            trigger_emergency_exit(format!(
                                "Privacy Curtain disabled after display change: {err}"
                            ));
                        }
                        continue;
                    }
                    WM_CURTAIN_CMD => {
                        while let Ok(cmd) = cmd_rx.try_recv() {
                            match cmd {
                                CurtainCmd::SetLock {
                                    lock_local_input,
                                    reply,
                                } => {
                                    let _ = reply.send(update_mouse_hook_for_lock(lock_local_input));
                                }
                                CurtainCmd::SetLanguage(new_lang) => {
                                    update_language_and_repaint(new_lang);
                                }
                            }
                        }
                        continue;
                    }
                    _ => {}
                }
            }
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        // Take state OUT of `CURTAIN_TLS` before calling `UnhookWindowsHookEx` / `DestroyWindow`
        // so synchronous Win32 teardown messages never observe a held `RefCell` borrow.
        let taken = CURTAIN_TLS.with(|cell| cell.borrow_mut().take());
        let auto_exit_reason = if let Some(mut st) = taken {
            if let Some(mh) = st.mouse_hook.take() {
                unsafe {
                    let _ = UnhookWindowsHookEx(mh);
                }
            }
            if let Some(kh) = st.kbd_hook.take() {
                unsafe {
                    let _ = UnhookWindowsHookEx(kh);
                }
            }
            destroy_windows(&mut st.windows);
            unsafe {
                if !st.bg_brush.0.is_null() {
                    let _ = DeleteObject(st.bg_brush.into());
                }
                if !st.title_font.0.is_null() {
                    let _ = DeleteObject(st.title_font.into());
                }
                if !st.sub_font.0.is_null() {
                    let _ = DeleteObject(st.sub_font.into());
                }
            }
            st.exit_reason
        } else {
            None
        };

        alive.store(false, Ordering::Release);
        if let Some(reason) = auto_exit_reason {
            on_auto_exit(reason);
        }
    }

    unsafe extern "system" fn curtain_keyboard_proc(
        code: i32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if code != HC_ACTION as i32 || lparam.0 == 0 {
            return unsafe { CallNextHookEx(None, code, wparam, lparam) };
        }
        let kb = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        let is_down = match wparam.0 as u32 {
            WM_KEYDOWN | WM_SYSKEYDOWN => true,
            WM_KEYUP | WM_SYSKEYUP => false,
            _ => return unsafe { CallNextHookEx(None, code, wparam, lparam) },
        };
        let vk = u16::try_from(kb.vkCode).unwrap_or(u16::MAX);
        let scan_code = (kb.scanCode & 0xFFFF) as u16;
        let flags = kb.flags.0;

        let mut decision = CURTAIN_TLS.with(|cell| {
            let Ok(mut guard) = cell.try_borrow_mut() else {
                return CurtainHookDecision::PassThrough;
            };
            let Some(st) = guard.as_mut() else {
                return CurtainHookDecision::PassThrough;
            };
            let lock = st.lock_local_input;
            classify_keyboard_hook_event(vk, scan_code, flags, is_down, lock, &mut st.filter)
        });

        // Safety fallback: if Ctrl or Alt was ALREADY held before the curtain hook installed,
        // `phys_down` wouldn't have seen the down edge. On physical Escape key-down, also consult
        // `GetAsyncKeyState` (guarding against lone AltGr synthetic LCTRL).
        if decision != CurtainHookDecision::EmergencyEscape
            && is_down
            && vk == VK_ESCAPE
            && (flags & (LLKHF_INJECTED_BIT | LLKHF_LOWER_IL_INJECTED_BIT)) == 0
        {
            let async_ctrl = unsafe {
                (GetAsyncKeyState(VK_LCONTROL as i32) as u16 & 0x8000) != 0
                    || (GetAsyncKeyState(VK_RCONTROL as i32) as u16 & 0x8000) != 0
            };
            let async_alt = unsafe {
                (GetAsyncKeyState(VK_LMENU as i32) as u16 & 0x8000) != 0
                    || (GetAsyncKeyState(VK_RMENU as i32) as u16 & 0x8000) != 0
            };
            let lone_altgr = CURTAIN_TLS.with(|cell| {
                cell.try_borrow()
                    .ok()
                    .and_then(|g| {
                        g.as_ref()
                            .map(|st| st.filter.is_altgr_fake_lctrl_down() && !st.filter.ctrl_held())
                    })
                    .unwrap_or(false)
            });
            if async_ctrl && async_alt && !lone_altgr {
                decision = CurtainHookDecision::EmergencyEscape;
            }
        }

        match decision {
            CurtainHookDecision::PassThrough => unsafe {
                CallNextHookEx(None, code, wparam, lparam)
            },
            CurtainHookDecision::Swallow => LRESULT(1),
            CurtainHookDecision::EmergencyEscape => {
                trigger_emergency_exit(
                    "Privacy Curtain unlocked locally via Ctrl+Alt+Esc.",
                );
                LRESULT(1)
            }
        }
    }

    unsafe extern "system" fn curtain_mouse_proc(
        code: i32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if code != HC_ACTION as i32 || lparam.0 == 0 {
            return unsafe { CallNextHookEx(None, code, wparam, lparam) };
        }
        let ms = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) };
        let msg = wparam.0 as u32;
        let decision = CURTAIN_TLS.with(|cell| {
            let Ok(mut guard) = cell.try_borrow_mut() else {
                return CurtainHookDecision::PassThrough;
            };
            let Some(st) = guard.as_mut() else {
                return CurtainHookDecision::PassThrough;
            };
            let lock = st.lock_local_input;
            classify_mouse_hook_event_stateful(msg, ms.mouseData, ms.flags, lock, &mut st.filter)
        });
        match decision {
            CurtainHookDecision::PassThrough => unsafe {
                CallNextHookEx(None, code, wparam, lparam)
            },
            CurtainHookDecision::Swallow | CurtainHookDecision::EmergencyEscape => LRESULT(1),
        }
    }

    unsafe extern "system" fn curtain_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match msg {
            WM_ERASEBKGND => return LRESULT(1),
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
                if !hdc.0.is_null() {
                    let (bg_brush, title_font, sub_font, language) = CURTAIN_TLS.with(|cell| {
                        cell.try_borrow()
                            .ok()
                            .and_then(|g| {
                                g.as_ref().map(|st| {
                                    (st.bg_brush, st.title_font, st.sub_font, st.language)
                                })
                            })
                            .unwrap_or((
                                HBRUSH::default(),
                                HFONT::default(),
                                HFONT::default(),
                                ResolvedLanguage::ENGLISH,
                            ))
                    });

                    let rc = ps.rcPaint;
                    if !bg_brush.0.is_null() {
                        unsafe {
                            let _ = FillRect(hdc, &rc, bg_brush);
                        }
                    }

                    let mut client_rc = RECT::default();
                    let _ = unsafe {
                        windows::Win32::UI::WindowsAndMessaging::GetClientRect(hwnd, &mut client_rc)
                    };
                    let center_y = (client_rc.top + client_rc.bottom) / 2;
                    let margin = 32;
                    let text_width = (client_rc.right - client_rc.left - margin * 2).max(160);
                    let (title_text, sub_text) = curtain_overlay_strings(language);
                    let mut title_w: Vec<u16> = title_text.encode_utf16().collect();
                    let mut sub_w: Vec<u16> = sub_text.encode_utf16().collect();

                    unsafe {
                        SetBkMode(hdc, TRANSPARENT);
                    }

                    let title_h = if !title_font.0.is_null() {
                        let old = unsafe { SelectObject(hdc, title_font.into()) };
                        let mut mrc = RECT {
                            left: 0,
                            top: 0,
                            right: text_width,
                            bottom: 0,
                        };
                        let measured = unsafe {
                            DrawTextW(
                                hdc,
                                &mut title_w,
                                &mut mrc,
                                DT_CENTER | DT_WORDBREAK | DT_NOPREFIX | DT_CALCRECT,
                            )
                        };
                        unsafe {
                            let _ = SelectObject(hdc, old);
                        }
                        measured.max(mrc.bottom - mrc.top).max(28)
                    } else {
                        0
                    };

                    let sub_h = if !sub_font.0.is_null() {
                        let old = unsafe { SelectObject(hdc, sub_font.into()) };
                        let mut mrc = RECT {
                            left: 0,
                            top: 0,
                            right: text_width,
                            bottom: 0,
                        };
                        let measured = unsafe {
                            DrawTextW(
                                hdc,
                                &mut sub_w,
                                &mut mrc,
                                DT_CENTER | DT_WORDBREAK | DT_NOPREFIX | DT_CALCRECT,
                            )
                        };
                        unsafe {
                            let _ = SelectObject(hdc, old);
                        }
                        measured.max(mrc.bottom - mrc.top).max(20)
                    } else {
                        0
                    };

                    let gap = 12;
                    let total_h = title_h + gap + sub_h;
                    let top_y = (center_y - total_h / 2).max(client_rc.top + 16);
                    let left_x = client_rc.left + margin;
                    let right_x = (client_rc.right - margin).max(left_x + 160);

                    if !title_font.0.is_null() {
                        let old = unsafe { SelectObject(hdc, title_font.into()) };
                        unsafe {
                            SetTextColor(hdc, COLORREF(0x00E7_E4E4)); // #E4E4E7
                        }
                        let mut title_rc = RECT {
                            left: left_x,
                            top: top_y,
                            right: right_x,
                            bottom: top_y + title_h + 4,
                        };
                        unsafe {
                            let _ = DrawTextW(
                                hdc,
                                &mut title_w,
                                &mut title_rc,
                                DT_CENTER | DT_WORDBREAK | DT_NOPREFIX,
                            );
                            let _ = SelectObject(hdc, old);
                        }
                    }

                    if !sub_font.0.is_null() {
                        let old = unsafe { SelectObject(hdc, sub_font.into()) };
                        unsafe {
                            SetTextColor(hdc, COLORREF(0x0098_8E8E)); // #8E8E98
                        }
                        let mut sub_rc = RECT {
                            left: left_x,
                            top: top_y + title_h + gap,
                            right: right_x,
                            bottom: top_y + title_h + gap + sub_h + 4,
                        };
                        unsafe {
                            let _ = DrawTextW(
                                hdc,
                                &mut sub_w,
                                &mut sub_rc,
                                DT_CENTER | DT_WORDBREAK | DT_NOPREFIX,
                            );
                            let _ = SelectObject(hdc, old);
                        }
                    }

                    unsafe {
                        let _ = EndPaint(hwnd, &ps);
                    }
                }
                return LRESULT(0);
            }
            WM_DISPLAYCHANGE => {
                // Re-sync asynchronously via thread message so we never destroy the window from
                // inside its own synchronous `WM_DISPLAYCHANGE` WndProc frame.
                let tid = unsafe { GetCurrentThreadId() };
                unsafe {
                    let _ = PostThreadMessageW(tid, WM_CURTAIN_SYNC_GEOMETRY, WPARAM(0), LPARAM(0));
                }
                return LRESULT(0);
            }
            WM_TIMER if wparam.0 == TIMER_WATCHDOG_ID => {
                let stop_now = CURTAIN_TLS.with(|cell| {
                    cell.try_borrow()
                        .ok()
                        .and_then(|g| g.as_ref().map(|st| st.stop_requested.load(Ordering::Acquire)))
                        .unwrap_or(false)
                });
                if stop_now {
                    unsafe {
                        PostQuitMessage(0);
                    }
                } else if crate::desktop_switch::is_input_desktop_secure() {
                    trigger_emergency_exit(
                        "Privacy Curtain disabled automatically on Secure Desktop (UAC / Lock Screen).",
                    );
                } else {
                    // Clone HWNDs out of CURTAIN_TLS before calling synchronous `SetWindowPos` so
                    // re-entrant window/hook callbacks never contend on the TLS `RefCell` borrow.
                    let hwnds: Vec<HWND> = CURTAIN_TLS.with(|cell| {
                        cell.try_borrow()
                            .ok()
                            .and_then(|g| g.as_ref().map(|st| st.windows.clone()))
                            .unwrap_or_default()
                    });
                    for w in hwnds {
                        unsafe {
                            let _ = SetWindowPos(
                                w,
                                Some(HWND_TOPMOST),
                                0,
                                0,
                                0,
                                0,
                                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                            );
                        }
                    }
                }
                return LRESULT(0);
            }
            _ => {}
        }

        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyboard_hook_allows_injected_remote_input_even_when_locked() {
        let mut st = LocalInputFilterState::new();
        assert_eq!(
            classify_keyboard_hook_event(0x41, 0x1E, LLKHF_INJECTED_BIT, true, true, &mut st),
            CurtainHookDecision::PassThrough
        );
        assert_eq!(
            classify_keyboard_hook_event(
                0x41,
                0x1E,
                LLKHF_LOWER_IL_INJECTED_BIT,
                true,
                true,
                &mut st
            ),
            CurtainHookDecision::PassThrough
        );
    }

    #[test]
    fn keyboard_hook_swallows_physical_keys_when_locked_and_pairs_key_up_cleanly() {
        let mut st = LocalInputFilterState::new();
        // Key-up for a key held BEFORE curtain activated passes through so local OS never sticks.
        assert_eq!(
            classify_keyboard_hook_event(0x42, 0x30, 0, false, true, &mut st),
            CurtainHookDecision::PassThrough
        );
        // Physical key-down while locked is swallowed, and its matching key-up is also swallowed.
        assert_eq!(
            classify_keyboard_hook_event(0x41, 0x1E, 0, true, true, &mut st),
            CurtainHookDecision::Swallow
        );
        assert_eq!(
            classify_keyboard_hook_event(0x41, 0x1E, 0, false, true, &mut st),
            CurtainHookDecision::Swallow
        );
        // Subsequent stray key-up passes through.
        assert_eq!(
            classify_keyboard_hook_event(0x41, 0x1E, 0, false, true, &mut st),
            CurtainHookDecision::PassThrough
        );
    }

    #[test]
    fn keyboard_hook_unconditionally_permits_ctrl_alt_del_and_triggers_ctrl_alt_esc() {
        let mut st = LocalInputFilterState::new();
        assert_eq!(
            classify_keyboard_hook_event(VK_LCONTROL, 0x1D, 0, true, true, &mut st),
            CurtainHookDecision::Swallow
        );
        assert_eq!(
            classify_keyboard_hook_event(VK_LMENU, 0x38, 0, true, true, &mut st),
            CurtainHookDecision::Swallow
        );
        // Ctrl+Alt+Del must NEVER be swallowed
        assert_eq!(
            classify_keyboard_hook_event(VK_DELETE, 0x53, 0, true, true, &mut st),
            CurtainHookDecision::PassThrough
        );
        // Ctrl+Alt+Esc triggers EmergencyEscape whether lock_local_input is true or false
        assert_eq!(
            classify_keyboard_hook_event(VK_ESCAPE, 0x01, 0, true, true, &mut st),
            CurtainHookDecision::EmergencyEscape
        );
        assert_eq!(
            classify_keyboard_hook_event(VK_ESCAPE, 0x01, 0, true, false, &mut st),
            CurtainHookDecision::EmergencyEscape
        );
    }

    #[test]
    fn keyboard_hook_ignores_altgr_synthetic_lctrl_for_escape_chord() {
        let mut st = LocalInputFilterState::new();
        // European AltGr sequence: synthetic LCTRL (scan 0x021D) + RMENU
        assert_eq!(
            classify_keyboard_hook_event(
                VK_LCONTROL,
                WIN_ALTGR_SYNTHETIC_LCTRL_SCAN,
                0,
                true,
                false,
                &mut st
            ),
            CurtainHookDecision::PassThrough
        );
        assert_eq!(
            classify_keyboard_hook_event(VK_RMENU, 0x38, 0, true, false, &mut st),
            CurtainHookDecision::PassThrough
        );
        // Pressing Esc with only AltGr held must NOT trigger Ctrl+Alt+Esc!
        assert_eq!(
            classify_keyboard_hook_event(VK_ESCAPE, 0x01, 0, true, false, &mut st),
            CurtainHookDecision::PassThrough
        );

        // Holding REAL Left Ctrl + AltGr (synthetic LCTRL + RMENU) + Esc MUST trigger EmergencyEscape!
        let mut st2 = LocalInputFilterState::new();
        assert_eq!(
            classify_keyboard_hook_event(VK_LCONTROL, 0x1D, 0, true, true, &mut st2),
            CurtainHookDecision::Swallow
        );
        assert_eq!(
            classify_keyboard_hook_event(
                VK_LCONTROL,
                WIN_ALTGR_SYNTHETIC_LCTRL_SCAN,
                0,
                true,
                true,
                &mut st2
            ),
            CurtainHookDecision::Swallow
        );
        assert_eq!(
            classify_keyboard_hook_event(VK_RMENU, 0x38, 0, true, true, &mut st2),
            CurtainHookDecision::Swallow
        );
        assert_eq!(
            classify_keyboard_hook_event(VK_ESCAPE, 0x01, 0, true, true, &mut st2),
            CurtainHookDecision::EmergencyEscape
        );

        // Pre-held physical Left Ctrl before lock + AltGr pressed during lock: releasing physical
        // Left Ctrl BEFORE AltGr MUST pass through (never swallowed by AltGr's synthetic LCTRL)!
        let mut st3 = LocalInputFilterState::new();
        // Physical LCTRL was already held before curtain locked (`swallowed_vks[VK_LCONTROL] == false`).
        // AltGr down emits synthetic LCTRL (scan 0x021D) + RMENU while locked:
        assert_eq!(
            classify_keyboard_hook_event(
                VK_LCONTROL,
                WIN_ALTGR_SYNTHETIC_LCTRL_SCAN,
                0,
                true,
                true,
                &mut st3
            ),
            CurtainHookDecision::Swallow
        );
        assert_eq!(
            classify_keyboard_hook_event(VK_RMENU, 0x38, 0, true, true, &mut st3),
            CurtainHookDecision::Swallow
        );
        // Releasing pre-held physical LCTRL (scan 0x1D) must PassThrough!
        assert_eq!(
            classify_keyboard_hook_event(VK_LCONTROL, 0x1D, 0, false, true, &mut st3),
            CurtainHookDecision::PassThrough
        );
        // Releasing AltGr synthetic LCTRL (scan 0x021D) must still Swallow cleanly!
        assert_eq!(
            classify_keyboard_hook_event(
                VK_LCONTROL,
                WIN_ALTGR_SYNTHETIC_LCTRL_SCAN,
                0,
                false,
                true,
                &mut st3
            ),
            CurtainHookDecision::Swallow
        );
    }

    #[test]
    fn mouse_hook_passes_injected_and_swallows_physical_only_when_locked() {
        assert_eq!(
            classify_mouse_hook_event(LLMHF_INJECTED_BIT, true),
            CurtainHookDecision::PassThrough
        );
        assert_eq!(
            classify_mouse_hook_event(LLMHF_LOWER_IL_INJECTED_BIT, true),
            CurtainHookDecision::PassThrough
        );
        assert_eq!(
            classify_mouse_hook_event(0, true),
            CurtainHookDecision::Swallow
        );
        assert_eq!(
            classify_mouse_hook_event(0, false),
            CurtainHookDecision::PassThrough
        );

        // Stateful mouse hook: pre-held button-up passes through so OS drag state never sticks,
        // while a new click initiated under curtain swallows both down & up edges cleanly.
        let mut st = LocalInputFilterState::new();
        assert_eq!(
            classify_mouse_hook_event_stateful(WM_LBUTTONUP_U32, 0, 0, true, &mut st),
            CurtainHookDecision::PassThrough
        );
        assert_eq!(
            classify_mouse_hook_event_stateful(WM_LBUTTONDOWN_U32, 0, 0, true, &mut st),
            CurtainHookDecision::Swallow
        );
        assert_eq!(
            classify_mouse_hook_event_stateful(WM_LBUTTONUP_U32, 0, 0, true, &mut st),
            CurtainHookDecision::Swallow
        );
        assert_eq!(
            classify_mouse_hook_event_stateful(WM_LBUTTONUP_U32, 0, 0, true, &mut st),
            CurtainHookDecision::PassThrough
        );
    }

    #[test]
    fn curtain_gdi_font_face_charset_and_localized_overlay_strings_cover_all_scripts() {
        assert_eq!(CURTAIN_FONT_CHARSET, 1, "must use DEFAULT_CHARSET");
        assert_eq!(curtain_gdi_font_face(Locale::En), "Segoe UI");
        assert_eq!(curtain_gdi_font_face(Locale::Pl), "Segoe UI");
        assert_eq!(curtain_gdi_font_face(Locale::Ru), "Segoe UI");
        assert_eq!(curtain_gdi_font_face(Locale::Uk), "Segoe UI");
        assert_eq!(curtain_gdi_font_face(Locale::Ja), "Yu Gothic UI");
        assert_eq!(curtain_gdi_font_face(Locale::ZhCn), "Microsoft YaHei UI");
        assert_eq!(curtain_gdi_font_face(Locale::Ko), "Malgun Gothic");

        let (en_title, en_sub) = curtain_overlay_strings(ResolvedLanguage::ENGLISH);
        assert_eq!(en_title, "VersyxDesk Privacy Curtain Active");
        assert!(en_sub.contains("Ctrl+Alt+Del"));
        assert!(en_sub.contains("Ctrl+Alt+Esc"));

        let (ps_title, ps_sub) = curtain_overlay_strings(ResolvedLanguage::pseudo());
        assert!(ps_title.starts_with('[') && ps_title.ends_with(']'));
        assert!(ps_sub.starts_with('[') && ps_sub.ends_with(']'));
        assert_ne!(en_title, ps_title);
        assert_ne!(en_sub, ps_sub);

        // `set_language` before activation updates stored language cleanly without blocking.
        let mgr = HostCurtainManager::new();
        mgr.set_language(ResolvedLanguage::new(Locale::Ja));
        mgr.set_language(ResolvedLanguage::pseudo());

        // All 11 translated locales (8 European + 3 East Asian CJK) must map the right GDI face
        // and translate the curtain notice while keeping safety escape chords verbatim.
        for (loc, expected_face) in [
            (Locale::De, "Segoe UI"),
            (Locale::Fr, "Segoe UI"),
            (Locale::Es, "Segoe UI"),
            (Locale::It, "Segoe UI"),
            (Locale::PtBr, "Segoe UI"),
            (Locale::Pl, "Segoe UI"),
            (Locale::Ru, "Segoe UI"),
            (Locale::Uk, "Segoe UI"),
            (Locale::Ja, "Yu Gothic UI"),
            (Locale::ZhCn, "Microsoft YaHei UI"),
            (Locale::Ko, "Malgun Gothic"),
        ] {
            assert_eq!(curtain_gdi_font_face(loc), expected_face);
            let (title, sub) = curtain_overlay_strings(ResolvedLanguage::new(loc));
            assert_ne!(title, en_title, "{loc:?} curtain title must be translated");
            assert_ne!(sub, en_sub, "{loc:?} curtain subtitle must be translated");
            assert!(
                sub.contains("Ctrl+Alt+Del"),
                "{loc:?} curtain subtitle missing Ctrl+Alt+Del: {sub}"
            );
            assert!(
                sub.contains("Ctrl+Alt+Esc"),
                "{loc:?} curtain subtitle missing Ctrl+Alt+Esc: {sub}"
            );
        }
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn live_windows_curtain_enable_verify_affinity_and_clean_teardown() {
        if crate::desktop_switch::is_input_desktop_secure() {
            // Headless CI / locked workstation cannot open interactive Default desktop.
            return;
        }
        let mgr = HostCurtainManager::new();
        let cb: AutoExitCallback = Arc::new(|_| {});
        match mgr.enable(false, cb) {
            Ok(snap) => {
                assert!(snap.active);
                assert!(!snap.local_input_locked);
                assert!(mgr.snapshot().active);
                // Live lock toggle without flicker
                let snap2 = mgr
                    .enable(true, Arc::new(|_| {}))
                    .expect("updating lock_local_input should succeed");
                assert!(snap2.active);
                assert!(snap2.local_input_locked);
                // Clean RAII teardown
                assert!(mgr.disable());
                assert!(!mgr.snapshot().active);
                assert!(!mgr.disable());
            }
            Err(err) => {
                // Headless CI runners without DWM/monitors must fail closed cleanly with active=false.
                assert!(!mgr.snapshot().active, "fail-closed must leave curtain inactive: {err}");
            }
        }
    }
}
