use crate::types::NewlineMode;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyEventStep {
    pub keysym: u32,
    pub pressed: u8, // 0 or 1
}

#[derive(Debug, Clone)]
pub struct WindowsPresetShortcut {
    pub id: &'static str,
    pub label: &'static str,
    pub combo: &'static str,
    pub keys: &'static [&'static str],
    pub description: &'static str,
}

pub mod keysym {
    pub const SHIFT: u32 = 0xffe1;
    pub const SHIFT_RIGHT: u32 = 0xffe2;
    pub const CTRL: u32 = 0xffe3;
    pub const CTRL_RIGHT: u32 = 0xffe4;
    pub const ALT: u32 = 0xffe9;
    pub const ALT_RIGHT: u32 = 0xffea;
    pub const ALT_GR: u32 = 0xfe03;
    pub const WIN: u32 = 0xffeb;
    pub const SUPER_RIGHT: u32 = 0xffec;
    pub const CAPS_LOCK: u32 = 0xffe5;
    pub const NUM_LOCK: u32 = 0xff7f;
    pub const SCROLL_LOCK: u32 = 0xff14;

    pub const ENTER: u32 = 0xff0d;
    pub const TAB: u32 = 0xff09;
    pub const BACKSPACE: u32 = 0xff08;
    pub const ESCAPE: u32 = 0xff1b;
    pub const DELETE: u32 = 0xffff;
    pub const INSERT: u32 = 0xff63;
    pub const HOME: u32 = 0xff50;
    pub const END: u32 = 0xff57;
    pub const PAGE_UP: u32 = 0xff55;
    pub const PAGE_DOWN: u32 = 0xff56;
    pub const UP: u32 = 0xff52;
    pub const DOWN: u32 = 0xff54;
    pub const LEFT: u32 = 0xff51;
    pub const RIGHT: u32 = 0xff53;
    pub const SPACE: u32 = 0x0020;
    pub const MENU: u32 = 0xff67;
    pub const PRINT_SCREEN: u32 = 0xff61;
    pub const PAUSE: u32 = 0xff13;

    pub const F1: u32 = 0xffbe;
    pub const F2: u32 = 0xffbf;
    pub const F3: u32 = 0xffc0;
    pub const F4: u32 = 0xffc1;
    pub const F5: u32 = 0xffc2;
    pub const F6: u32 = 0xffc3;
    pub const F7: u32 = 0xffc4;
    pub const F8: u32 = 0xffc5;
    pub const F9: u32 = 0xffc6;
    pub const F10: u32 = 0xffc7;
    pub const F11: u32 = 0xffc8;
    pub const F12: u32 = 0xffc9;
}

pub fn resolve_keysym(key: &str) -> Option<u32> {
    if key.is_empty() {
        return None;
    }
    let trimmed = key.trim();
    if trimmed.is_empty() && key == " " {
        return Some(keysym::SPACE);
    }

    let normalized: String = trimmed
        .to_lowercase()
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '_' && *c != '-')
        .collect();

    let named = match normalized.as_str() {
        "shift" | "shiftl" | "shiftleft" => Some(keysym::SHIFT),
        "shiftr" | "shiftright" => Some(keysym::SHIFT_RIGHT),
        "ctrl" | "control" | "ctrll" | "controll" | "controlleft" => Some(keysym::CTRL),
        "ctrlr" | "controlr" | "controlright" => Some(keysym::CTRL_RIGHT),
        "alt" | "altl" | "altleft" => Some(keysym::ALT),
        "altr" | "altright" => Some(keysym::ALT_RIGHT),
        "altgr" => Some(keysym::ALT_GR),
        "win" | "windows" | "meta" | "metal" | "metaleft" | "super" | "cmd" | "command"
        | "superl" | "superleft" => Some(keysym::WIN),
        "superr" | "superright" | "metar" | "metaright" => Some(keysym::SUPER_RIGHT),
        "capslock" => Some(keysym::CAPS_LOCK),
        "numlock" => Some(keysym::NUM_LOCK),
        "scrolllock" => Some(keysym::SCROLL_LOCK),

        "enter" | "return" => Some(keysym::ENTER),
        "tab" => Some(keysym::TAB),
        "backspace" | "bs" => Some(keysym::BACKSPACE),
        "escape" | "esc" => Some(keysym::ESCAPE),
        "delete" | "del" => Some(keysym::DELETE),
        "insert" | "ins" => Some(keysym::INSERT),
        "home" => Some(keysym::HOME),
        "end" => Some(keysym::END),
        "pageup" | "pgup" => Some(keysym::PAGE_UP),
        "pagedown" | "pgdn" => Some(keysym::PAGE_DOWN),
        "up" | "arrowup" => Some(keysym::UP),
        "down" | "arrowdown" => Some(keysym::DOWN),
        "left" | "arrowleft" => Some(keysym::LEFT),
        "right" | "arrowright" => Some(keysym::RIGHT),
        "space" | "spacebar" => Some(keysym::SPACE),
        "menu" | "contextmenu" => Some(keysym::MENU),
        "printscreen" | "prtsc" => Some(keysym::PRINT_SCREEN),
        "pause" => Some(keysym::PAUSE),

        "f1" => Some(keysym::F1),
        "f2" => Some(keysym::F2),
        "f3" => Some(keysym::F3),
        "f4" => Some(keysym::F4),
        "f5" => Some(keysym::F5),
        "f6" => Some(keysym::F6),
        "f7" => Some(keysym::F7),
        "f8" => Some(keysym::F8),
        "f9" => Some(keysym::F9),
        "f10" => Some(keysym::F10),
        "f11" => Some(keysym::F11),
        "f12" => Some(keysym::F12),

        "plus" => Some(0x002b),
        "minus" => Some(0x002d),
        "equal" | "equals" => Some(0x003d),
        "comma" => Some(0x002c),
        "period" | "dot" => Some(0x002e),
        "slash" => Some(0x002f),
        "backslash" => Some(0x005c),
        "semicolon" => Some(0x003b),
        "quote" => Some(0x0027),
        "backtick" => Some(0x0060),
        _ => None,
    };

    if named.is_some() {
        return named;
    }

    let mut chars = trimmed.chars();
    if let (Some(ch), None) = (chars.next(), chars.next()) {
        return Some(char_to_keysym(ch));
    }

    None
}

pub fn char_to_keysym(ch: char) -> u32 {
    if ch == '\n' || ch == '\r' {
        return keysym::ENTER;
    }
    if ch == '\t' {
        return keysym::TAB;
    }
    let cp = ch as u32;
    if (0x20..=0x7e).contains(&cp) || (0xa0..=0xff).contains(&cp) {
        return cp;
    }
    0x0100_0000 | cp
}

pub fn needs_shift_for_char(ch: char) -> bool {
    matches!(
        ch,
        '~' | '!'
            | '@'
            | '#'
            | '$'
            | '%'
            | '^'
            | '&'
            | '*'
            | '('
            | ')'
            | '_'
            | '+'
            | '{'
            | '}'
            | '|'
            | ':'
            | '"'
            | '<'
            | '>'
            | '?'
            | 'A'..='Z'
    )
}

pub fn text_to_key_events(text: &str, newline_mode: NewlineMode) -> Vec<KeyEventStep> {
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut steps = Vec::with_capacity(normalized.len() * 2);

    for ch in normalized.chars() {
        if ch == '\n' {
            let use_shift = newline_mode == NewlineMode::ShiftEnter;
            if use_shift {
                steps.push(KeyEventStep {
                    keysym: keysym::SHIFT,
                    pressed: 1,
                });
            }
            steps.push(KeyEventStep {
                keysym: keysym::ENTER,
                pressed: 1,
            });
            steps.push(KeyEventStep {
                keysym: keysym::ENTER,
                pressed: 0,
            });
            if use_shift {
                steps.push(KeyEventStep {
                    keysym: keysym::SHIFT,
                    pressed: 0,
                });
            }
            continue;
        }
        let ks = char_to_keysym(ch);
        let shift = needs_shift_for_char(ch);
        if shift {
            steps.push(KeyEventStep {
                keysym: keysym::SHIFT,
                pressed: 1,
            });
        }
        steps.push(KeyEventStep {
            keysym: ks,
            pressed: 1,
        });
        steps.push(KeyEventStep {
            keysym: ks,
            pressed: 0,
        });
        if shift {
            steps.push(KeyEventStep {
                keysym: keysym::SHIFT,
                pressed: 0,
            });
        }
    }

    steps
}

pub fn hotkey_to_key_events<S: AsRef<str>>(keys: &[S]) -> Vec<KeyEventStep> {
    let mut resolved = Vec::with_capacity(keys.len());
    for k in keys {
        if let Some(ks) = resolve_keysym(k.as_ref()) {
            resolved.push(ks);
        }
    }
    let mut steps = Vec::with_capacity(resolved.len() * 2);
    for &ks in &resolved {
        steps.push(KeyEventStep {
            keysym: ks,
            pressed: 1,
        });
    }
    for &ks in resolved.iter().rev() {
        steps.push(KeyEventStep {
            keysym: ks,
            pressed: 0,
        });
    }
    steps
}

pub const WINDOWS_SHORTCUTS: &[WindowsPresetShortcut] = &[
    WindowsPresetShortcut {
        id: "win",
        label: "Start",
        combo: "Win",
        keys: &["win"],
        description: "Open Windows Start Menu",
    },
    WindowsPresetShortcut {
        id: "cad",
        label: "Ctrl+Alt+Del",
        combo: "Ctrl+Alt+Del",
        keys: &["ctrl", "alt", "delete"],
        description: "Windows Security Screen",
    },
    WindowsPresetShortcut {
        id: "taskmgr",
        label: "Task Manager",
        combo: "Ctrl+Shift+Esc",
        keys: &["ctrl", "shift", "escape"],
        description: "Launch Task Manager directly",
    },
    WindowsPresetShortcut {
        id: "run",
        label: "Run Dialog",
        combo: "Win+R",
        keys: &["win", "r"],
        description: "Open Windows Run dialog",
    },
    WindowsPresetShortcut {
        id: "explorer",
        label: "File Explorer",
        combo: "Win+E",
        keys: &["win", "e"],
        description: "Open Windows File Explorer",
    },
    WindowsPresetShortcut {
        id: "desktop",
        label: "Show Desktop",
        combo: "Win+D",
        keys: &["win", "d"],
        description: "Minimize / restore all windows",
    },
    WindowsPresetShortcut {
        id: "alttab",
        label: "Switch Window",
        combo: "Alt+Tab",
        keys: &["alt", "tab"],
        description: "Switch active window",
    },
    WindowsPresetShortcut {
        id: "wintab",
        label: "Task View",
        combo: "Win+Tab",
        keys: &["win", "tab"],
        description: "Open Windows Task View",
    },
    WindowsPresetShortcut {
        id: "altf4",
        label: "Close Window",
        combo: "Alt+F4",
        keys: &["alt", "f4"],
        description: "Close active application",
    },
    WindowsPresetShortcut {
        id: "winx",
        label: "Power Menu",
        combo: "Win+X",
        keys: &["win", "x"],
        description: "Quick Link / Admin Menu",
    },
    WindowsPresetShortcut {
        id: "settings",
        label: "Settings",
        combo: "Win+I",
        keys: &["win", "i"],
        description: "Open Windows Settings",
    },
    WindowsPresetShortcut {
        id: "lock",
        label: "Lock PC",
        combo: "Win+L",
        keys: &["win", "l"],
        description: "Lock Windows session",
    },
];
