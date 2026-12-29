use crate::desktop::keysyms::resolve_keysym;
use crate::types::{ActionPreviewMeta, DesktopAction, HostGuardrails, NewlineMode, TypeMethod};
use std::collections::HashSet;

pub fn normalize_key_token(raw: &str) -> String {
    // Handle single literal punctuation/space keys before stripping whitespace/hyphens
    if raw == " " {
        return "space".to_string();
    }
    let trimmed = raw.trim();
    match trimmed {
        "-" => return "minus".to_string(),
        "." => return "period".to_string(),
        "/" => return "slash".to_string(),
        "+" => return "plus".to_string(),
        "=" => return "equal".to_string(),
        _ => {}
    }

    let cleaned: String = trimmed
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
        "dot" | "period" => "period".to_string(),
        "minus" | "hyphen" | "dash" => "minus".to_string(),
        "contextmenu" | "apps" | "menu" => "menu".to_string(),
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

fn hotkey_token_set<'a>(input: impl Into<HotkeyInput<'a>>) -> HashSet<String> {
    let raw_parts: Vec<&str> = match input.into() {
        HotkeyInput::Str(s) => s.split('+').collect(),
        HotkeyInput::Slice(slice) => slice.iter().map(|s| s.as_str()).collect(),
    };
    let mut set = HashSet::new();
    for p in raw_parts {
        let tok = normalize_key_token(p);
        if !tok.is_empty() {
            set.insert(tok);
        }
    }
    set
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

/// Liang-Barsky check: does the line segment `p0 -> p1` intersect the half-open box
/// `[rx0, rx1) x [ry0, ry1)`? Prevents dragging straight across a protected zone.
fn segment_intersects_rect(
    (x0, y0): (i64, i64),
    (x1, y1): (i64, i64),
    (rx0, ry0, rx1, ry1): (i64, i64, i64, i64),
) -> bool {
    if rx1 <= rx0 || ry1 <= ry0 {
        return false;
    }
    let min_x = rx0 as f64;
    let max_x = (rx1 - 1) as f64;
    let min_y = ry0 as f64;
    let max_y = (ry1 - 1) as f64;

    let dx = (x1 - x0) as f64;
    let dy = (y1 - y0) as f64;
    let mut t0 = 0.0_f64;
    let mut t1 = 1.0_f64;

    let checks = [
        (-dx, (x0 as f64) - min_x),
        (dx, max_x - (x0 as f64)),
        (-dy, (y0 as f64) - min_y),
        (dy, max_y - (y0 as f64)),
    ];
    for (p, q) in checks {
        if p.abs() < 1e-12 {
            if q < 0.0 {
                return false;
            }
        } else {
            let r = q / p;
            if p < 0.0 {
                if r > t1 {
                    return false;
                }
                if r > t0 {
                    t0 = r;
                }
            } else {
                if r < t0 {
                    return false;
                }
                if r < t1 {
                    t1 = r;
                }
            }
        }
    }
    t0 <= t1
}

fn matches_blocked_combo<'a>(
    blocked_entries: &'a [(String, HashSet<String>)],
    combo: &str,
) -> Option<&'a str> {
    let req_set = hotkey_token_set(combo);
    if req_set.is_empty() {
        return None;
    }
    blocked_entries
        .iter()
        .find(|(_, blocked_tokens)| blocked_tokens.is_subset(&req_set))
        .map(|(sig, _)| sig.as_str())
}

pub fn check_action_guardrails(
    action: &DesktopAction,
    guardrails: Option<&HostGuardrails>,
) -> Option<String> {
    let guardrails = guardrails?;

    let blocked_entries: Vec<(String, HashSet<String>)> = guardrails
        .blocked_hotkeys
        .iter()
        .map(|combo| {
            (
                normalize_hotkey_signature(combo.as_str()),
                hotkey_token_set(combo.as_str()),
            )
        })
        .filter(|(sig, set)| !sig.is_empty() && !set.is_empty())
        .collect();

    if !blocked_entries.is_empty() {
        match action {
            DesktopAction::Hotkey { keys } => {
                // Reject unresolvable key tokens so attackers cannot pad blocked hotkeys with bogus keys
                // (e.g. ["win", "l", "noop"]) that keysyms.rs would silently drop.
                for k in keys {
                    if resolve_keysym(k).is_none() {
                        return Some(format!(
                            "Blocked by host guardrail: unrecognized key token \"{k}\" in hotkey."
                        ));
                    }
                }
                let req_set = hotkey_token_set(keys.as_slice());
                if !req_set.is_empty() {
                    for (blocked_sig, blocked_tokens) in &blocked_entries {
                        // Block exact match OR any superset containing all keys of a blocked shortcut
                        // (e.g., win+l+shift still locks Windows!).
                        if blocked_tokens.is_subset(&req_set) {
                            return Some(format!(
                                "Blocked by host guardrail: hotkey \"{}\" matches protected shortcut \"{}\".",
                                normalize_hotkey_signature(keys.as_slice()),
                                blocked_sig
                            ));
                        }
                    }
                }
            }
            DesktopAction::PressKey { key } => {
                let single = [key.clone()];
                let sig = normalize_hotkey_signature(single.as_slice());
                if let Some(blocked_sig) = matches_blocked_combo(&blocked_entries, &sig) {
                    return Some(format!(
                        "Blocked by host guardrail: key \"{}\" is protected on this host.",
                        blocked_sig
                    ));
                }
            }
            DesktopAction::TypeText {
                text,
                submit,
                newline_mode,
                method,
                ..
            } => {
                if *method == Some(TypeMethod::Paste)
                    && let Some(blocked_sig) = matches_blocked_combo(&blocked_entries, "ctrl+v")
                {
                    return Some(format!(
                        "Blocked by host guardrail: paste uses protected hotkey \"{blocked_sig}\"."
                    ));
                }
                if submit.unwrap_or(false)
                    && let Some(blocked_sig) = matches_blocked_combo(&blocked_entries, "enter")
                {
                    return Some(format!(
                        "Blocked by host guardrail: submit uses protected key \"{blocked_sig}\"."
                    ));
                }
                if text.contains('\n') || text.contains('\r') {
                    let nl_sig = if *method == Some(TypeMethod::Paste)
                        || *newline_mode == Some(NewlineMode::Enter)
                    {
                        "enter"
                    } else {
                        "shift+enter"
                    };
                    if let Some(blocked_sig) = matches_blocked_combo(&blocked_entries, nl_sig) {
                        return Some(format!(
                            "Blocked by host guardrail: newline uses protected shortcut \"{blocked_sig}\"."
                        ));
                    }
                }
            }
            DesktopAction::TypeElement {
                text,
                clear_first,
                submit,
                newline_mode,
                method,
                ..
            } => {
                if clear_first.unwrap_or(false) {
                    if let Some(blocked_sig) = matches_blocked_combo(&blocked_entries, "ctrl+a") {
                        return Some(format!(
                            "Blocked by host guardrail: clearFirst uses protected hotkey \"{blocked_sig}\"."
                        ));
                    }
                    if let Some(blocked_sig) = matches_blocked_combo(&blocked_entries, "backspace") {
                        return Some(format!(
                            "Blocked by host guardrail: clearFirst uses protected key \"{blocked_sig}\"."
                        ));
                    }
                }
                if *method == Some(TypeMethod::Paste)
                    && let Some(blocked_sig) = matches_blocked_combo(&blocked_entries, "ctrl+v")
                {
                    return Some(format!(
                        "Blocked by host guardrail: paste uses protected hotkey \"{blocked_sig}\"."
                    ));
                }
                if submit.unwrap_or(false)
                    && let Some(blocked_sig) = matches_blocked_combo(&blocked_entries, "enter")
                {
                    return Some(format!(
                        "Blocked by host guardrail: submit uses protected key \"{blocked_sig}\"."
                    ));
                }
                if text.contains('\n') || text.contains('\r') {
                    let nl_sig = if *method == Some(TypeMethod::Paste)
                        || *newline_mode == Some(NewlineMode::Enter)
                    {
                        "enter"
                    } else {
                        "shift+enter"
                    };
                    if let Some(blocked_sig) = matches_blocked_combo(&blocked_entries, nl_sig) {
                        return Some(format!(
                            "Blocked by host guardrail: newline uses protected shortcut \"{blocked_sig}\"."
                        ));
                    }
                }
            }
            _ => {}
        }
    }

    if !guardrails.protected_zones.is_empty() {
        let mut points: Vec<(i32, i32)> = Vec::new();
        let mut drag_seg: Option<(i32, i32, i32, i32)> = None;
        match action {
            DesktopAction::Click { x, y, .. }
            | DesktopAction::DoubleClick { x, y }
            | DesktopAction::RightClick { x, y }
            | DesktopAction::Scroll { x, y, .. } => points.push((*x, *y)),
            DesktopAction::ClickElement {
                target,
                resolved_x,
                resolved_y,
                ..
            }
            | DesktopAction::TypeElement {
                target,
                resolved_x,
                resolved_y,
                ..
            } => {
                if let (Some(x), Some(y)) = (*resolved_x, *resolved_y) {
                    points.push((x, y));
                } else if let (Some(fx), Some(fy)) = (target.fallback_x, target.fallback_y) {
                    points.push((fx, fy));
                }
            }
            DesktopAction::Drag {
                from_x,
                from_y,
                to_x,
                to_y,
            } => {
                points.push((*from_x, *from_y));
                points.push((*to_x, *to_y));
                drag_seg = Some((*from_x, *from_y, *to_x, *to_y));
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

        if let Some((fx, fy, tx, ty)) = drag_seg {
            for z in &guardrails.protected_zones {
                let zx = i64::from(z.x);
                let zy = i64::from(z.y);
                let zx_end = zx.saturating_add(i64::from(z.width));
                let zy_end = zy.saturating_add(i64::from(z.height));
                if segment_intersects_rect(
                    (i64::from(fx), i64::from(fy)),
                    (i64::from(tx), i64::from(ty)),
                    (zx, zy, zx_end, zy_end),
                ) {
                    return Some(format!(
                        "Blocked by host guardrail: drag path ({fx}, {fy}) -> ({tx}, {ty}) crosses protected zone \"{}\".",
                        z.name
                    ));
                }
            }
        }
    }

    None
}

/// Evaluates `check_action_guardrails` on an already-prepared Ghost Action Preview action,
/// re-checking newline shortcuts (`enter` / `shift+enter`) if `meta.has_newline` indicates a
/// newline existed past the preview text cap, and flagging unrecognized hotkey tokens when
/// blocked hotkeys are configured.
///
/// Shared between desktop `viewport.rs` and the Mobile Companion Bridge so both surfaces render
/// identical guardrail annotations without double-truncating prepared preview actions.
pub fn evaluate_preview_guardrails(
    clamped_action: &DesktopAction,
    meta: &ActionPreviewMeta,
    guardrails: &HostGuardrails,
    unrecognized_hotkey_message: impl FnOnce() -> String,
) -> Option<String> {
    if let Some(v) = check_action_guardrails(clamped_action, Some(guardrails)) {
        return Some(v);
    }
    if meta.hotkey_has_unrecognized_key && !guardrails.blocked_hotkeys.is_empty() {
        return Some(unrecognized_hotkey_message());
    }
    if meta.has_newline {
        match clamped_action {
            DesktopAction::TypeText {
                submit,
                newline_mode,
                method,
                restore_clipboard,
                ..
            } => {
                let newline_probe = DesktopAction::TypeText {
                    text: "\n".to_string(),
                    submit: *submit,
                    newline_mode: *newline_mode,
                    method: *method,
                    restore_clipboard: *restore_clipboard,
                };
                return check_action_guardrails(&newline_probe, Some(guardrails));
            }
            DesktopAction::TypeElement {
                target,
                clear_first,
                submit,
                newline_mode,
                method,
                restore_clipboard,
                resolved_x,
                resolved_y,
                resolved_rect,
                resolved_label,
                resolved_is_password,
                ..
            } => {
                let newline_probe = DesktopAction::TypeElement {
                    target: target.clone(),
                    text: "\n".to_string(),
                    clear_first: *clear_first,
                    submit: *submit,
                    newline_mode: *newline_mode,
                    method: *method,
                    restore_clipboard: *restore_clipboard,
                    resolved_x: *resolved_x,
                    resolved_y: *resolved_y,
                    resolved_rect: *resolved_rect,
                    resolved_label: resolved_label.clone(),
                    resolved_is_password: *resolved_is_password,
                };
                return check_action_guardrails(&newline_probe, Some(guardrails));
            }
            _ => {}
        }
    }
    None
}

/// Prepares a sanitized, bounds-clamped Ghost Action Preview tuple `(action, meta, guardrail_violation)`
/// from either an unsanitized full `DesktopAction` (`already_prepared_meta == None`) or an
/// already-prepared `McpActivityRecord` preview (`already_prepared_meta == Some(...)`) without
/// ever double-truncating display text.
pub fn build_ghost_action_preview_parts(
    action: Option<&DesktopAction>,
    already_prepared_meta: Option<&ActionPreviewMeta>,
    guardrails: &HostGuardrails,
    remote_w: u32,
    remote_h: u32,
    unrecognized_hotkey_message: impl FnOnce() -> String,
) -> (Option<DesktopAction>, ActionPreviewMeta, Option<String>) {
    match (action, already_prepared_meta) {
        (Some(act), Some(existing_meta)) => {
            let clamped = act.clamp_to_desktop(remote_w, remote_h);
            let violation = evaluate_preview_guardrails(
                &clamped,
                existing_meta,
                guardrails,
                unrecognized_hotkey_message,
            );
            (Some(clamped), existing_meta.clone(), violation)
        }
        (Some(act), None) => {
            let clamped = act.clamp_to_desktop(remote_w, remote_h);
            let violation = check_action_guardrails(&clamped, Some(guardrails));
            let (sanitized, derived_meta) = clamped.prepare_for_preview();
            (Some(sanitized), derived_meta, violation)
        }
        (None, existing_meta) => (None, existing_meta.cloned().unwrap_or_default(), None),
    }
}
