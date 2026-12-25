use crate::types::{KeyDeckEntry, NewlineMode};
use std::collections::HashSet;

pub const MAX_KEY_DECK_ENTRIES: usize = 32;
pub const MAX_KEY_DECK_KEYS_PER_CHORD: usize = 6;
pub const MAX_KEY_DECK_LABEL_CHARS: usize = 40;
pub const MAX_KEY_DECK_DESC_CHARS: usize = 120;
pub const MAX_KEY_DECK_ID_CHARS: usize = 64;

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
        "shiftr" | "shiftright" | "rshift" => Some(keysym::SHIFT_RIGHT),
        "ctrl" | "control" | "ctrll" | "controll" | "controlleft" => Some(keysym::CTRL),
        "ctrlr" | "controlr" | "controlright" | "rctrl" => Some(keysym::CTRL_RIGHT),
        "alt" | "altl" | "altleft" => Some(keysym::ALT),
        "altr" | "altright" | "ralt" => Some(keysym::ALT_RIGHT),
        "altgr" => Some(keysym::ALT_GR),
        "win" | "windows" | "meta" | "metal" | "metaleft" | "super" | "cmd" | "command"
        | "superl" | "superleft" => Some(keysym::WIN),
        "superr" | "superright" | "metar" | "metaright" | "rwin" => Some(keysym::SUPER_RIGHT),
        "capslock" | "caps" => Some(keysym::CAPS_LOCK),
        "numlock" | "numlk" => Some(keysym::NUM_LOCK),
        "scrolllock" | "scrlk" => Some(keysym::SCROLL_LOCK),

        "enter" | "return" => Some(keysym::ENTER),
        "tab" => Some(keysym::TAB),
        "backspace" | "bs" | "bksp" => Some(keysym::BACKSPACE),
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

/// Returns the default global Windows Key Deck populated from `WINDOWS_SHORTCUTS`.
pub fn default_global_key_deck() -> Vec<KeyDeckEntry> {
    WINDOWS_SHORTCUTS
        .iter()
        .map(|sc| KeyDeckEntry {
            id: sc.id.to_string(),
            label: sc.label.to_string(),
            keys: sc.keys.iter().map(|k| (*k).to_string()).collect(),
            description: Some(sc.description.to_string()),
        })
        .collect()
}

fn is_bidi_or_control(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{200E}'
                | '\u{200F}'
                | '\u{202A}'..='\u{202E}'
                | '\u{2066}'..='\u{2069}'
                | '\u{061C}'
        )
}

fn sanitize_key_deck_text(raw: &str, max_chars: usize) -> String {
    raw.trim()
        .chars()
        .filter(|c| !is_bidi_or_control(*c))
        .take(max_chars)
        .collect::<String>()
        .trim()
        .to_string()
}

pub fn is_valid_key_deck_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_KEY_DECK_ID_CHARS
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn slugify_key_deck_id(label: &str, fallback_idx: usize) -> String {
    let mut slug = String::with_capacity(32);
    let mut prev_dash = false;
    for ch in label.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !slug.is_empty() && !prev_dash {
            slug.push('-');
            prev_dash = true;
        }
        if slug.len() >= 32 {
            break;
        }
    }
    let trimmed = slug.trim_matches('-');
    if trimmed.is_empty() {
        format!("kd-{}", fallback_idx + 1)
    } else {
        format!("kd-{trimmed}")
    }
}

/// Validates and canonicalizes a single key token into a form accepted by `resolve_keysym`.
pub fn canonicalize_key_token(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        if raw == " " {
            return Some("space".to_string());
        }
        return None;
    }
    resolve_keysym(trimmed)?;

    // Check literal punctuation BEFORE stripping `-` and `_` so `"-"` reliably canonicalizes
    // to `"minus"` instead of falling through as raw `"-"`.
    match trimmed {
        "+" => return Some("plus".to_string()),
        "-" => return Some("minus".to_string()),
        "=" => return Some("equal".to_string()),
        "," => return Some("comma".to_string()),
        "." => return Some("period".to_string()),
        "/" => return Some("slash".to_string()),
        "\\" => return Some("backslash".to_string()),
        ";" => return Some("semicolon".to_string()),
        "'" => return Some("quote".to_string()),
        "`" => return Some("backtick".to_string()),
        _ => {}
    }

    let normalized: String = trimmed
        .to_lowercase()
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '_' && *c != '-')
        .collect();

    let canonical = match normalized.as_str() {
        "shift" | "shiftl" | "shiftleft" => "shift",
        "shiftr" | "shiftright" | "rshift" => "shiftr",
        "ctrl" | "control" | "ctrll" | "controll" | "controlleft" => "ctrl",
        "ctrlr" | "controlr" | "controlright" | "rctrl" => "ctrlr",
        "alt" | "altl" | "altleft" => "alt",
        "altr" | "altright" | "ralt" => "altr",
        "altgr" => "altgr",
        "win" | "windows" | "meta" | "metal" | "metaleft" | "super" | "cmd" | "command"
        | "superl" | "superleft" => "win",
        "superr" | "superright" | "metar" | "metaright" | "rwin" => "superr",
        "capslock" | "caps" => "capslock",
        "numlock" | "numlk" => "numlock",
        "scrolllock" | "scrlk" => "scrolllock",
        "enter" | "return" => "enter",
        "tab" => "tab",
        "backspace" | "bs" | "bksp" => "backspace",
        "escape" | "esc" => "escape",
        "delete" | "del" => "delete",
        "insert" | "ins" => "insert",
        "home" => "home",
        "end" => "end",
        "pageup" | "pgup" => "pageup",
        "pagedown" | "pgdn" => "pagedown",
        "up" | "arrowup" => "up",
        "down" | "arrowdown" => "down",
        "left" | "arrowleft" => "left",
        "right" | "arrowright" => "right",
        "space" | "spacebar" => "space",
        "menu" | "contextmenu" => "menu",
        "printscreen" | "prtsc" => "printscreen",
        "pause" => "pause",
        "f1" => "f1",
        "f2" => "f2",
        "f3" => "f3",
        "f4" => "f4",
        "f5" => "f5",
        "f6" => "f6",
        "f7" => "f7",
        "f8" => "f8",
        "f9" => "f9",
        "f10" => "f10",
        "f11" => "f11",
        "f12" => "f12",
        "plus" => "plus",
        "minus" => "minus",
        "equal" | "equals" => "equal",
        "comma" => "comma",
        "period" | "dot" => "period",
        "slash" => "slash",
        "backslash" => "backslash",
        "semicolon" => "semicolon",
        "quote" => "quote",
        "backtick" => "backtick",
        _ => {
            let mut chars = trimmed.chars();
            if let (Some(ch), None) = (chars.next(), chars.next()) {
                if ch.is_ascii_alphabetic() {
                    return Some(ch.to_ascii_lowercase().to_string());
                }
                if !is_bidi_or_control(ch) {
                    return Some(ch.to_string());
                }
            }
            return None;
        }
    };
    Some(canonical.to_string())
}

/// Parses a human-entered key chord string (e.g. `"Win+V"`, `"Ctrl+Shift+P"`, `"Ctrl++"`,
/// `"Ctrl + +"`, `"Plus+Ctrl"`, `"Ctrl+-"`) into canonical key tokens accepted by `hotkey_to_key_events`.
pub fn parse_key_deck_chord(input: &str) -> Result<Vec<String>, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err("Enter a key chord (for example: Win+V or Ctrl+Shift+P).".into());
    }
    if trimmed == "+" {
        return Ok(vec!["plus".to_string()]);
    }

    // Handle trailing literal "+" even with intervening whitespace (e.g. `"Ctrl++"` or `"Ctrl + +"`).
    let (body, trailing_plus) = if let Some(before_last) = trimmed.strip_suffix('+') {
        let before_last_trimmed = before_last.trim_end();
        if let Some(prefix) = before_last_trimmed.strip_suffix('+') {
            (prefix, true)
        } else {
            (trimmed, false)
        }
    } else {
        (trimmed, false)
    };

    let mut raw_tokens: Vec<&str> = body.split('+').map(str::trim).collect();
    if trailing_plus {
        raw_tokens.push("plus");
    }

    let mut keys = Vec::with_capacity(raw_tokens.len());
    let mut seen = HashSet::new();
    for tok in raw_tokens {
        if tok.is_empty() {
            return Err(format!(
                "Invalid key chord \"{trimmed}\" (unexpected empty segment around '+')."
            ));
        }
        let canon = canonicalize_key_token(tok)
            .ok_or_else(|| format!("Unrecognized key \"{tok}\" in chord \"{trimmed}\"."))?;
        if seen.insert(canon.clone()) {
            keys.push(canon);
        }
        if keys.len() > MAX_KEY_DECK_KEYS_PER_CHORD {
            return Err(format!(
                "Key chord can contain at most {MAX_KEY_DECK_KEYS_PER_CHORD} keys."
            ));
        }
    }

    if keys.is_empty() {
        return Err("Enter at least one valid key.".into());
    }
    Ok(keys)
}

/// Formats a single canonical key token for UI display (`"win"` -> `"Win"`, `"v"` -> `"V"`).
pub fn format_key_token_display(token: &str) -> String {
    let lower = token.trim().to_ascii_lowercase();
    match lower.as_str() {
        "ctrl" | "control" => "Ctrl".into(),
        "ctrlr" => "RCtrl".into(),
        "alt" => "Alt".into(),
        "altr" => "RAlt".into(),
        "altgr" => "AltGr".into(),
        "shift" => "Shift".into(),
        "shiftr" => "RShift".into(),
        "win" | "super" | "meta" => "Win".into(),
        "superr" => "RWin".into(),
        "enter" | "return" => "Enter".into(),
        "tab" => "Tab".into(),
        "backspace" | "bs" | "bksp" => "Bksp".into(),
        "escape" | "esc" => "Esc".into(),
        "delete" | "del" => "Del".into(),
        "insert" | "ins" => "Ins".into(),
        "home" => "Home".into(),
        "end" => "End".into(),
        "pageup" | "pgup" => "PgUp".into(),
        "pagedown" | "pgdn" => "PgDn".into(),
        "up" | "arrowup" => "Up".into(),
        "down" | "arrowdown" => "Down".into(),
        "left" | "arrowleft" => "Left".into(),
        "right" | "arrowright" => "Right".into(),
        "space" => "Space".into(),
        "menu" => "Menu".into(),
        "printscreen" | "prtsc" => "PrtSc".into(),
        "pause" => "Pause".into(),
        "capslock" | "caps" => "Caps".into(),
        "numlock" | "numlk" => "NumLk".into(),
        "scrolllock" | "scrlk" => "ScrLk".into(),
        "plus" => "+".into(),
        "minus" => "-".into(),
        "equal" => "=".into(),
        "comma" => ",".into(),
        "period" => ".".into(),
        "slash" => "/".into(),
        "backslash" => "\\".into(),
        "semicolon" => ";".into(),
        "quote" => "'".into(),
        "backtick" => "`".into(),
        s if s.starts_with('f') && s.len() <= 3 && s[1..].bytes().all(|b| b.is_ascii_digit()) => {
            s.to_ascii_uppercase()
        }
        s if s.chars().count() == 1 => s.to_ascii_uppercase(),
        _ => token.trim().to_string(),
    }
}

/// Formats a key sequence (`["ctrl", "shift", "p"]`) into a display combo (`"Ctrl+Shift+P"`).
/// Uses `"Plus"` when `"plus"` is non-final in a multi-key chord so every formatted combo
/// round-trips unambiguously through `parse_key_deck_chord`.
pub fn format_key_deck_combo<S: AsRef<str>>(keys: &[S]) -> String {
    let last_idx = keys.len().saturating_sub(1);
    keys.iter()
        .enumerate()
        .map(|(idx, k)| {
            let raw = k.as_ref().trim();
            if idx < last_idx && (raw.eq_ignore_ascii_case("plus") || raw == "+") {
                "Plus".to_string()
            } else {
                format_key_token_display(raw)
            }
        })
        .collect::<Vec<_>>()
        .join("+")
}

/// Generates a unique bounded Key Deck ID (`<= MAX_KEY_DECK_ID_CHARS`) by truncating the base
/// *before* appending `"-{n}"` so max-length colliding IDs always terminate in O(1) retries.
fn dedup_key_deck_id(base: String, seen_ids: &mut HashSet<String>) -> String {
    if seen_ids.insert(base.clone()) {
        return base;
    }
    let mut n = 2usize;
    loop {
        let suffix = format!("-{n}");
        let max_base = MAX_KEY_DECK_ID_CHARS.saturating_sub(suffix.len());
        let prefix: String = base.chars().take(max_base).collect();
        let candidate = format!("{prefix}{suffix}");
        if seen_ids.insert(candidate.clone()) {
            return candidate;
        }
        n += 1;
    }
}

/// Validates and normalizes a single `KeyDeckEntry`.
pub fn sanitize_key_deck_entry(
    entry: KeyDeckEntry,
    fallback_idx: usize,
) -> Result<KeyDeckEntry, String> {
    let label = sanitize_key_deck_text(&entry.label, MAX_KEY_DECK_LABEL_CHARS);
    if label.is_empty() {
        return Err("Shortcut label is required.".into());
    }
    if entry.keys.is_empty() {
        return Err(format!("Shortcut \"{label}\" must specify at least one key."));
    }
    if entry.keys.len() > MAX_KEY_DECK_KEYS_PER_CHORD {
        return Err(format!(
            "Shortcut \"{label}\" can have at most {MAX_KEY_DECK_KEYS_PER_CHORD} keys."
        ));
    }

    let mut clean_keys = Vec::with_capacity(entry.keys.len());
    let mut seen_keys = HashSet::new();
    for raw_k in &entry.keys {
        let canon = canonicalize_key_token(raw_k).ok_or_else(|| {
            format!("Shortcut \"{label}\" contains unrecognized key \"{raw_k}\".")
        })?;
        if seen_keys.insert(canon.clone()) {
            clean_keys.push(canon);
        }
    }
    if clean_keys.is_empty() {
        return Err(format!("Shortcut \"{label}\" must specify at least one valid key."));
    }

    let clean_id = {
        let trimmed = entry.id.trim();
        if is_valid_key_deck_id(trimmed) {
            trimmed.to_string()
        } else {
            slugify_key_deck_id(&label, fallback_idx)
        }
    };

    let description = entry
        .description
        .as_deref()
        .map(|d| sanitize_key_deck_text(d, MAX_KEY_DECK_DESC_CHARS))
        .filter(|d| !d.is_empty());

    Ok(KeyDeckEntry {
        id: clean_id,
        label,
        keys: clean_keys,
        description,
    })
}

/// Strictly validates a full Key Deck list (used for UI saves and REST `PUT`).
pub fn sanitize_key_deck_list_strict(entries: Vec<KeyDeckEntry>) -> Result<Vec<KeyDeckEntry>, String> {
    if entries.len() > MAX_KEY_DECK_ENTRIES {
        return Err(format!(
            "Key Deck supports at most {MAX_KEY_DECK_ENTRIES} shortcuts per scope."
        ));
    }
    let mut out = Vec::with_capacity(entries.len());
    let mut seen_ids = HashSet::new();
    for (idx, entry) in entries.into_iter().enumerate() {
        let mut clean = sanitize_key_deck_entry(entry, idx)?;
        clean.id = dedup_key_deck_id(clean.id, &mut seen_ids);
        out.push(clean);
    }
    Ok(out)
}

/// Leniently sanitizes a persisted Key Deck loaded from `config.json` or `.vxdbackup`.
pub fn sanitize_loaded_key_deck(entries: Vec<KeyDeckEntry>) -> Vec<KeyDeckEntry> {
    let mut out = Vec::with_capacity(entries.len().min(MAX_KEY_DECK_ENTRIES));
    let mut seen_ids = HashSet::new();
    for (idx, entry) in entries.into_iter().enumerate() {
        let Ok(mut clean) = sanitize_key_deck_entry(entry, idx) else {
            continue;
        };
        clean.id = dedup_key_deck_id(clean.id, &mut seen_ids);
        out.push(clean);
        if out.len() >= MAX_KEY_DECK_ENTRIES {
            break;
        }
    }
    out
}
