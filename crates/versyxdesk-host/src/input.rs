use std::collections::HashSet;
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

pub fn enable_per_monitor_dpi_awareness() {
    #[cfg(target_os = "windows")]
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

#[derive(Default)]
pub struct InputInjector {
    held_buttons: u8,
    held_keys: HashSet<u32>,
    held_ctrl: bool,
    held_alt: bool,
    held_win: bool,
}

impl InputInjector {
    pub fn new() -> Self {
        Self::default()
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
            let gx = monitor.x + x.clamp(0, max_x);
            let gy = monitor.y + y.clamp(0, max_y);

            let denom_x = (vw - 1).max(1) as i64;
            let denom_y = (vh - 1).max(1) as i64;
            let abs_x = (((gx - vx) as i64 * 65535 + denom_x / 2) / denom_x).clamp(0, 65535) as i32;
            let abs_y = (((gy - vy) as i64 * 65535 + denom_y / 2) / denom_y).clamp(0, 65535) as i32;

            let next_mask = button_mask & 0x07;
            let changed = self.held_buttons ^ next_mask;

            let mut inputs: Vec<INPUT> = Vec::with_capacity(6);
            inputs.push(make_mouse_input(
                abs_x,
                abs_y,
                0,
                MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
            ));

            if (changed & 0x01) != 0 {
                let flag = if (next_mask & 0x01) != 0 {
                    MOUSEEVENTF_LEFTDOWN
                } else {
                    MOUSEEVENTF_LEFTUP
                };
                inputs.push(make_mouse_input(
                    abs_x,
                    abs_y,
                    0,
                    flag | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                ));
            }
            if (changed & 0x02) != 0 {
                let flag = if (next_mask & 0x02) != 0 {
                    MOUSEEVENTF_MIDDLEDOWN
                } else {
                    MOUSEEVENTF_MIDDLEUP
                };
                inputs.push(make_mouse_input(
                    abs_x,
                    abs_y,
                    0,
                    flag | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                ));
            }
            if (changed & 0x04) != 0 {
                let flag = if (next_mask & 0x04) != 0 {
                    MOUSEEVENTF_RIGHTDOWN
                } else {
                    MOUSEEVENTF_RIGHTUP
                };
                inputs.push(make_mouse_input(
                    abs_x,
                    abs_y,
                    0,
                    flag | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                ));
            }

            if wheel_delta_y != 0 {
                inputs.push(make_mouse_input(
                    0,
                    0,
                    wheel_delta_y as i32 as u32,
                    MOUSEEVENTF_WHEEL,
                ));
            }
            if wheel_delta_x != 0 {
                inputs.push(make_mouse_input(
                    0,
                    0,
                    wheel_delta_x as i32 as u32,
                    MOUSEEVENTF_HWHEEL,
                ));
            }

            self.held_buttons = next_mask;
            send_win32_inputs(&inputs);
        }

        #[cfg(not(target_os = "windows"))]
        {
            let _ = (monitor, x, y, button_mask, wheel_delta_y, wheel_delta_x);
        }
    }

    pub fn inject_key(&mut self, keysym: u32, pressed: bool) {
        match keysym {
            0xFFE3 | 0xFFE4 => self.held_ctrl = pressed,
            0xFFE9 | 0xFFEA | 0xFE03 => self.held_alt = pressed,
            0xFFEB | 0xFFEC => self.held_win = pressed,
            _ => {}
        }

        if pressed {
            self.held_keys.insert(keysym);
        } else {
            self.held_keys.remove(&keysym);
        }

        #[cfg(target_os = "windows")]
        {
            let modifier_chord = self.held_ctrl || self.held_alt || self.held_win;

            // Use hardware scancodes for modifiers, special/nav/function keys, and Ctrl/Alt/Win chords.
            let is_special = (0xFE00..=0xFFFF).contains(&keysym);
            if (is_special || modifier_chord)
                && let Some((extended, scancode)) = keysym_to_rdp_scancode(keysym)
            {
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
                return;
            }

            // Use layout-independent Unicode injection for printable characters (preserves UK/US/Intl punctuation).
            if let Some(ch) = keysym_to_printable_char(keysym) {
                let mut utf16 = [0u16; 2];
                let encoded = ch.encode_utf16(&mut utf16);
                let mut flags = KEYEVENTF_UNICODE;
                if !pressed {
                    flags |= KEYEVENTF_KEYUP;
                }
                let inputs: Vec<INPUT> = encoded
                    .iter()
                    .map(|&unit| INPUT {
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
                    })
                    .collect();
                send_win32_inputs(&inputs);
                return;
            }

            // Final fallback to scancode mapping if available.
            if let Some((extended, scancode)) = keysym_to_rdp_scancode(keysym) {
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
        }
    }

    /// Release all held mouse buttons and keys so disconnect never leaves stuck modifiers.
    pub fn release_all(&mut self) {
        #[cfg(target_os = "windows")]
        {
            if self.held_buttons != 0 {
                let mut inputs = Vec::new();
                if (self.held_buttons & 0x01) != 0 {
                    inputs.push(make_mouse_input(0, 0, 0, MOUSEEVENTF_LEFTUP));
                }
                if (self.held_buttons & 0x02) != 0 {
                    inputs.push(make_mouse_input(0, 0, 0, MOUSEEVENTF_MIDDLEUP));
                }
                if (self.held_buttons & 0x04) != 0 {
                    inputs.push(make_mouse_input(0, 0, 0, MOUSEEVENTF_RIGHTUP));
                }
                send_win32_inputs(&inputs);
                self.held_buttons = 0;
            }
        }

        let keys: Vec<u32> = self.held_keys.drain().collect();
        for ks in keys {
            self.inject_key(ks, false);
        }
        self.held_ctrl = false;
        self.held_alt = false;
        self.held_win = false;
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
