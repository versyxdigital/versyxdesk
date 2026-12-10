use crate::desktop_switch::{InputDesktopTracker, send_sas_ctrl_alt_del};
use std::collections::HashMap;
use std::sync::mpsc as std_mpsc;
use std::time::{Duration, Instant};
use versyxdesk_core::desktop::direct_rdp::keysym_to_rdp_scancode;
use versyxdesk_core::types::MonitorInfo;

#[cfg(target_os = "windows")]
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
#[cfg(target_os = "windows")]
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY,
    KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE, KEYEVENTF_UNICODE, MOUSEEVENTF_ABSOLUTE,
    MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN,
    MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP,
    MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL, MOUSEINPUT, SendInput, VIRTUAL_KEY,
};
#[cfg(target_os = "windows")]
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};

const MAX_ACTIVE_KEYS: usize = 64;

pub fn enable_per_monitor_dpi_awareness() {
    #[cfg(target_os = "windows")]
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

#[derive(Debug, Clone, Copy)]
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
}

impl InputThreadHandle {
    pub fn spawn(allow_sas: bool) -> Self {
        let (tx, rx) = std_mpsc::sync_channel::<InputCommand>(512);
        std::thread::Builder::new()
            .name("versyxdesk-host-input".into())
            .spawn(move || {
                let mut injector = InputInjector::new();
                let mut tracker = InputDesktopTracker::new();
                let _ = tracker.sync_to_input_desktop();
                let mut last_sync = Instant::now();

                while let Ok(cmd) = rx.recv() {
                    if last_sync.elapsed() >= Duration::from_millis(80) {
                        let _ = tracker.sync_to_input_desktop();
                        last_sync = Instant::now();
                    }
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
                }
                injector.release_all();
            })
            .ok();

        Self { tx }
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

    pub fn send_key(&self, keysym: u32, pressed: bool) {
        let _ = self.tx.try_send(InputCommand::Key { keysym, pressed });
    }

    pub fn release_all(&self) {
        let _ = self.tx.try_send(InputCommand::ReleaseAll);
    }
}

#[derive(Default)]
pub struct InputInjector {
    held_buttons: u8,
    active_keys: HashMap<u32, InjectedKeyMode>,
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
            let changed = self.held_buttons ^ next_mask;

            let mut inputs = [INPUT::default(); 6];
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

    pub fn inject_key(&mut self, keysym: u32, pressed: bool) {
        let mode = if pressed {
            // Compute injection mode BEFORE inserting so we know current modifier chord accurately.
            let modifier_chord = self.has_ctrl() || self.has_alt() || self.has_win();
            let is_special = (0xFE00..=0xFFFF).contains(&keysym);
            let is_shift_space = keysym == 0x0020 && self.has_shift();

            let chosen = if (is_special || modifier_chord || is_shift_space)
                && let Some((extended, scancode)) = keysym_to_rdp_scancode(keysym)
            {
                Some(InjectedKeyMode::Scancode(extended, scancode))
            } else if let Some(ch) = keysym_to_printable_char(keysym) {
                Some(InjectedKeyMode::Unicode(ch))
            } else {
                keysym_to_rdp_scancode(keysym).map(|(ext, sc)| InjectedKeyMode::Scancode(ext, sc))
            };

            if let Some(m) = chosen
                && (self.active_keys.contains_key(&keysym) || self.active_keys.len() < MAX_ACTIVE_KEYS)
            {
                self.active_keys.insert(keysym, m);
            }
            chosen
        } else if let Some(recorded) = self.active_keys.remove(&keysym) {
            // Release using the EXACT mode (Scancode vs Unicode) used on press, even if
            // Ctrl/Alt/Win/Shift was released first.
            Some(recorded)
        } else {
            // Unpaired key-up fallback
            let is_special = (0xFE00..=0xFFFF).contains(&keysym);
            if is_special
                && let Some((extended, scancode)) = keysym_to_rdp_scancode(keysym)
            {
                Some(InjectedKeyMode::Scancode(extended, scancode))
            } else if let Some(ch) = keysym_to_printable_char(keysym) {
                Some(InjectedKeyMode::Unicode(ch))
            } else {
                keysym_to_rdp_scancode(keysym).map(|(ext, sc)| InjectedKeyMode::Scancode(ext, sc))
            }
        };

        if let Some(m) = mode {
            send_key_mode(m, pressed);
        }
    }

    /// Release all held mouse buttons and keys (non-modifiers first, then modifiers) so
    /// disconnect or host shutdown never leaves stuck keys on Windows.
    pub fn release_all(&mut self) {
        #[cfg(target_os = "windows")]
        {
            if self.held_buttons != 0 {
                let mut inputs = [INPUT::default(); 3];
                let mut count = 0usize;
                if (self.held_buttons & 0x01) != 0 {
                    inputs[count] = make_mouse_input(0, 0, 0, MOUSEEVENTF_LEFTUP);
                    count += 1;
                }
                if (self.held_buttons & 0x02) != 0 {
                    inputs[count] = make_mouse_input(0, 0, 0, MOUSEEVENTF_MIDDLEUP);
                    count += 1;
                }
                if (self.held_buttons & 0x04) != 0 {
                    inputs[count] = make_mouse_input(0, 0, 0, MOUSEEVENTF_RIGHTUP);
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
fn send_win32_inputs(inputs: &[INPUT]) {
    if inputs.is_empty() {
        return;
    }
    unsafe {
        let _ = SendInput(inputs, std::mem::size_of::<INPUT>() as i32);
    }
}
