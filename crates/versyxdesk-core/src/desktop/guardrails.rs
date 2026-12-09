use crate::types::{DesktopAction, HostGuardrails};
use std::collections::HashSet;

pub fn normalize_key_token(raw: &str) -> String {
    let cleaned: String = raw
        .trim()
        .to_lowercase()
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '_' && *c != '-')
        .collect();
    match cleaned.as_str() {
        "control" | "controll" | "controlr" | "controlleft" | "controlright" | "ctrl"
        | "ctrll" | "ctrlr" => "ctrl".to_string(),
        "shift" | "shiftl" | "shiftr" | "shiftleft" | "shiftright" => "shift".to_string(),
        "alt" | "altl" | "altr" | "altleft" | "altright" | "altgr" => "alt".to_string(),
        "win" | "windows" | "meta" | "metal" | "metar" | "metaleft" | "metaright"
        | "super" | "cmd" | "command" | "superl" | "superr" | "superleft" | "superright" => {
            "win".to_string()
        }
        "esc" => "escape".to_string(),
        "del" => "delete".to_string(),
        "bs" => "backspace".to_string(),
        "return" => "enter".to_string(),
        "prtsc" | "prtscr" | "printscreen" | "sysrq" => "printscreen".to_string(),
        "ins" | "insert" => "insert".to_string(),
        "pgup" | "pageup" | "prior" => "pageup".to_string(),
        "pgdn" | "pagedown" | "next" => "pagedown".to_string(),
        "spacebar" | "space" => "space".to_string(),
        "arrowup" | "up" => "up".to_string(),
        "arrowdown" | "down" => "down".to_string(),
        "arrowleft" | "left" => "left".to_string(),
        "arrowright" | "right" => "right".to_string(),
        _ => cleaned,
    }
}

fn is_modifier(tok: &str) -> bool {
    matches!(tok, "ctrl" | "alt" | "shift" | "win")
}

pub enum HotkeyInput<'a> {
    Str(&'a str),
    Slice(&'a [String]),
}

impl<'a> From<&'a str> for HotkeyInput<'a> {
    fn from(s: &'a str) -> Self {
        Self::Str(s)
    }
}

impl<'a> From<&'a [String]> for HotkeyInput<'a> {
    fn from(s: &'a [String]) -> Self {
        Self::Slice(s)
    }
}

impl<'a> From<&'a Vec<String>> for HotkeyInput<'a> {
    fn from(s: &'a Vec<String>) -> Self {
        Self::Slice(s.as_slice())
    }
}

pub fn normalize_hotkey_signature<'a>(input: impl Into<HotkeyInput<'a>>) -> String {
    let raw_parts: Vec<&str> = match input.into() {
        HotkeyInput::Str(s) => s.split('+').collect(),
        HotkeyInput::Slice(slice) => slice.iter().map(|s| s.as_str()).collect(),
    };

    let mut seen = HashSet::new();
    let mut modifiers = Vec::new();
    let mut non_modifiers = Vec::new();

    for p in raw_parts {
        let tok = normalize_key_token(p);
        if tok.is_empty() || !seen.insert(tok.clone()) {
            continue;
        }
        if is_modifier(&tok) {
            modifiers.push(tok);
        } else {
            non_modifiers.push(tok);
        }
    }

    modifiers.sort();
    non_modifiers.sort();
    modifiers.extend(non_modifiers);
    modifiers.join("+")
}

pub fn normalize_hotkey_from_strs(parts: &[&str]) -> String {
    let owned: Vec<String> = parts.iter().map(|s| (*s).to_string()).collect();
    normalize_hotkey_signature(owned.as_slice())
}

pub fn default_host_guardrails() -> HostGuardrails {
    HostGuardrails::default()
}

pub fn check_action_guardrails(
    action: &DesktopAction,
    guardrails: Option<&HostGuardrails>,
) -> Option<String> {
    let guardrails = guardrails?;

    let blocked_set: HashSet<String> = guardrails
        .blocked_hotkeys
        .iter()
        .map(|combo| normalize_hotkey_signature(combo.as_str()))
        .filter(|s| !s.is_empty())
        .collect();

    if !blocked_set.is_empty() {
        match action {
            DesktopAction::Hotkey { keys } => {
                let sig = normalize_hotkey_signature(keys.as_slice());
                if !sig.is_empty() && blocked_set.contains(&sig) {
                    return Some(format!(
                        "Blocked by host guardrail: hotkey \"{}\" is protected on this host.",
                        sig
                    ));
                }
            }
            DesktopAction::PressKey { key } => {
                let single = [key.clone()];
                let sig = normalize_hotkey_signature(single.as_slice());
                if !sig.is_empty() && blocked_set.contains(&sig) {
                    return Some(format!(
                        "Blocked by host guardrail: key \"{}\" is protected on this host.",
                        sig
                    ));
                }
            }
            _ => {}
        }
    }

    if !guardrails.protected_zones.is_empty() {
        let mut points: Vec<(i32, i32)> = Vec::new();
        match action {
            DesktopAction::Click { x, y, .. }
            | DesktopAction::DoubleClick { x, y }
            | DesktopAction::RightClick { x, y }
            | DesktopAction::Scroll { x, y, .. } => points.push((*x, *y)),
            DesktopAction::Drag {
                from_x,
                from_y,
                to_x,
                to_y,
            } => {
                points.push((*from_x, *from_y));
                points.push((*to_x, *to_y));
            }
            _ => {}
        }

        for (px, py) in points {
            let px64 = i64::from(px);
            let py64 = i64::from(py);
            for z in &guardrails.protected_zones {
                let zx = i64::from(z.x);
                let zy = i64::from(z.y);
                let zx_end = zx.saturating_add(i64::from(z.width));
                let zy_end = zy.saturating_add(i64::from(z.height));
                if px64 >= zx && px64 < zx_end && py64 >= zy && py64 < zy_end {
                    return Some(format!(
                        "Blocked by host guardrail: coordinate ({}, {}) falls inside protected zone \"{}\".",
                        px, py, z.name
                    ));
                }
            }
        }
    }

    None
}
