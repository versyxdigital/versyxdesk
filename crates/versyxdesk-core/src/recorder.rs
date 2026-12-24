use crate::desktop::keysyms::{keysym, resolve_keysym};
use crate::desktop::ui_tree::{UiElementNode, UiRect, is_sensitive_password_hint};
use crate::playbooks::{
    MAX_PLAYBOOK_STEPS, UpsertPlaybookInput, extract_template_placeholders, is_valid_param_name,
};
use crate::types::{
    ActionSequenceStepInput, MouseButton, PlaybookKind, PlaybookParam, TypeMethod,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::time::Instant;

const DOUBLE_CLICK_MAX_MS: u64 = 500;
const DOUBLE_CLICK_MAX_DELTA_PX: i32 = 6;
const DRAG_MIN_DELTA_PX: i32 = 8;
const MAX_RECORDED_TYPED_CHARS: usize = 4_096;
const DEFAULT_RECORDED_DELAY_MS: u64 = 180;
const MAX_RECORDED_DELAY_MS: u64 = 1_500;
/// X11 `XK_KP_Enter` keysym emitted by `keyboard_grab` for Numpad Enter.
const KEYSYM_KP_ENTER: u32 = 0xff8d;

/// Semantic UI Automation control snapshot asynchronously attached to a recorded human click.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordedControlSnap {
    pub role: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub automation_id: Option<String>,
    #[serde(default)]
    pub is_password: bool,
    pub rect: UiRect,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub process_name: Option<String>,
}

impl RecordedControlSnap {
    pub fn from_node(
        node: &UiElementNode,
        window_title: Option<String>,
        process_name: Option<String>,
    ) -> Self {
        let is_password = node.is_password
            || is_sensitive_password_hint(
                &node.role,
                &node.name,
                node.automation_id.as_deref(),
                node.class_name.as_deref(),
            );
        Self {
            role: node.role.clone(),
            name: node.name.clone(),
            automation_id: node.automation_id.clone(),
            is_password,
            rect: node.rect,
            window_title,
            process_name,
        }
    }

    pub fn has_semantic_identity(&self) -> bool {
        !self.name.trim().is_empty()
            || self
                .automation_id
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty())
    }

    pub fn is_text_input_role(&self) -> bool {
        matches!(
            self.role.as_str(),
            "edit" | "combobox" | "document" | "password" | "custom"
        )
    }

    pub fn display_label(&self) -> String {
        if !self.name.trim().is_empty() {
            let short: String = self.name.chars().take(36).collect();
            let ell = if self.name.chars().count() > 36 {
                "…"
            } else {
                ""
            };
            format!("[{}] \"{short}{ell}\"", self.role)
        } else if let Some(ref aid) = self.automation_id {
            format!("[{}] #{aid}", self.role)
        } else {
            format!("[{}]", self.role)
        }
    }
}

/// Operator-configurable parameter template binding attached to a recorded typing step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordedStepParamConfig {
    pub enabled: bool,
    pub param_name: String,
    pub default_value: String,
    pub required: bool,
    pub secret: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordedStepKind {
    Click {
        x: i32,
        y: i32,
        button: MouseButton,
        double_click: bool,
    },
    Drag {
        from_x: i32,
        from_y: i32,
        to_x: i32,
        to_y: i32,
    },
    TypeText {
        text: String,
        submit: bool,
        method: TypeMethod,
        /// Preserved for `TypeMethod::Paste` injections from the Controls Instant Paste panel.
        restore_clipboard: bool,
        /// True when typing targeted a password/PIN control; plaintext is wiped and never stored.
        redacted_literal: bool,
        /// ID of the recorded click step that focused this input field (tracks password controls
        /// reliably across `Ctrl+A`/Backspace, step reordering, and click-step deletion).
        source_click_id: Option<u64>,
    },
    PressKey {
        key: String,
    },
    Hotkey {
        keys: Vec<String>,
    },
}

#[derive(Debug, Clone)]
pub struct RecordedStep {
    pub id: u64,
    pub kind: RecordedStepKind,
    pub snap: Option<RecordedControlSnap>,
    /// When `true` and `snap` has semantic identity, compiles to `click_element` / `type_element`
    /// with coordinate fallback; when `false`, compiles to raw coordinates.
    pub use_semantic: bool,
    pub param: Option<RecordedStepParamConfig>,
    pub delay_after_ms: u64,
    pub timestamp_ms: u64,
}

impl RecordedStep {
    pub fn summary_label(&self) -> String {
        self.summary_label_with_param_override(None)
    }

    pub fn summary_label_with_param_override(&self, live_param_name: Option<&str>) -> String {
        match &self.kind {
            RecordedStepKind::Click {
                x,
                y,
                button,
                double_click,
            } => {
                let verb = if *double_click {
                    "Double-click"
                } else if *button == MouseButton::Right {
                    "Right-click"
                } else if *button == MouseButton::Middle {
                    "Middle-click"
                } else {
                    "Click"
                };
                if self.use_semantic
                    && let Some(ref snap) = self.snap
                    && snap.has_semantic_identity()
                {
                    format!("{verb} {}", snap.display_label())
                } else {
                    format!("{verb} ({x}, {y})")
                }
            }
            RecordedStepKind::Drag {
                from_x,
                from_y,
                to_x,
                to_y,
            } => format!("Drag ({from_x}, {from_y}) → ({to_x}, {to_y})"),
            RecordedStepKind::TypeText {
                text,
                submit,
                method,
                redacted_literal,
                ..
            } => {
                let verb = if *method == TypeMethod::Paste {
                    "Paste"
                } else {
                    "Type"
                };
                let ent = if *submit { " + Enter" } else { "" };
                if let Some(ref p) = self.param
                    && (p.enabled || *redacted_literal)
                {
                    let display_name = live_param_name
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or(&p.param_name);
                    let mask = if p.secret || *redacted_literal {
                        " [secret]"
                    } else {
                        ""
                    };
                    format!("{verb} {{{{{display_name}}}}}{mask}{ent}")
                } else if *redacted_literal {
                    format!("{verb} \"••••\"{ent}")
                } else {
                    let preview = text.replace("\r\n", "↵").replace('\n', "↵");
                    let short: String = preview.chars().take(32).collect();
                    let ell = if preview.chars().count() > 32 {
                        "…"
                    } else {
                        ""
                    };
                    format!("{verb} \"{short}{ell}\"{ent}")
                }
            }
            RecordedStepKind::PressKey { key } => format!("Press {key}"),
            RecordedStepKind::Hotkey { keys } => format!("Hotkey {}", keys.join(" + ")),
        }
    }
}

#[derive(Debug, Clone)]
struct PendingMousePress {
    step_id: u64,
    x: i32,
    y: i32,
    button: MouseButton,
}

/// Pure-Rust workflow recorder that captures live human mouse/keyboard interactions, merges noisy
/// events (typing runs, double-clicks, drags), attaches async UI Automation control snaps with
/// automatic proactive + retroactive password redaction, and compiles into a validated
/// `ActionSequence` Playbook.
#[derive(Debug, Clone)]
pub struct PlaybookRecorder {
    pub session_id: String,
    pub host_id: String,
    started_at: Instant,
    next_step_id: u64,
    pub steps: Vec<RecordedStep>,
    pub limit_reached: bool,
    active_mouse_down: Option<PendingMousePress>,
    /// Tracks the last recorded click step that may currently own keyboard focus (preserved across
    /// intra-field editing keys like `Ctrl+A`, `Backspace`, `Delete`, `Home`, `End`, and arrows).
    active_focus_click_id: Option<u64>,
    /// Click step IDs whose async UIA snap resolved `is_password == true` (retained even if the
    /// click step is later deleted or reordered in Review).
    password_click_ids: HashSet<u64>,
}

impl PlaybookRecorder {
    pub fn new(session_id: impl Into<String>, host_id: impl Into<String>) -> Self {
        Self {
            session_id: session_id.into(),
            host_id: host_id.into(),
            started_at: Instant::now(),
            next_step_id: 1,
            steps: Vec::new(),
            limit_reached: false,
            active_mouse_down: None,
            active_focus_click_id: None,
            password_click_ids: HashSet::new(),
        }
    }

    fn elapsed_ms(&self) -> u64 {
        self.started_at.elapsed().as_millis() as u64
    }

    fn alloc_id(&mut self) -> u64 {
        let id = self.next_step_id;
        self.next_step_id = self.next_step_id.saturating_add(1);
        id
    }

    fn update_prev_step_delay(&mut self, now_ms: u64) {
        if let Some(prev) = self.steps.last_mut() {
            let delta = now_ms.saturating_sub(prev.timestamp_ms);
            prev.delay_after_ms = delta.clamp(80, MAX_RECORDED_DELAY_MS);
        }
    }

    fn can_push_new_step(&mut self) -> bool {
        if self.steps.len() >= MAX_PLAYBOOK_STEPS {
            self.limit_reached = true;
            false
        } else {
            self.limit_reached = false;
            true
        }
    }

    /// Clears any in-flight mouse-down drag state (e.g. on focus loss, modifier release, or detach).
    pub fn cancel_pending_mouse_press(&mut self) {
        self.active_mouse_down = None;
    }

    /// Clears both pending mouse-down and focused-click tracking (e.g. when the user interacts
    /// with a secondary monitor tile in Side-by-Side mode).
    pub fn reset_focus_tracking(&mut self) {
        self.active_mouse_down = None;
        self.active_focus_click_id = None;
    }

    /// Returns a unique valid ASCII parameter name derived from an optional hint (e.g. a UIA
    /// control label like `"Search Query"` -> `"search_query"`).
    fn suggest_unique_param_name(&self, hint: Option<&str>, fallback_prefix: &str) -> String {
        let base = hint
            .map(sanitize_param_slug)
            .filter(|s| !s.is_empty() && is_valid_param_name(s))
            .unwrap_or_else(|| fallback_prefix.to_string());
        let used: HashSet<&str> = self
            .steps
            .iter()
            .filter_map(|s| s.param.as_ref().map(|p| p.param_name.as_str()))
            .collect();
        if !used.contains(base.as_str()) {
            return base;
        }
        for idx in 2..=99 {
            let candidate = format!("{base}_{idx}");
            if candidate.len() <= 48 && !used.contains(candidate.as_str()) {
                return candidate;
            }
        }
        format!("param_{}", self.next_step_id)
    }

    fn snap_for_click_id(&self, click_id: u64) -> Option<&RecordedControlSnap> {
        self.steps
            .iter()
            .find(|s| s.id == click_id && matches!(s.kind, RecordedStepKind::Click { .. }))
            .and_then(|s| s.snap.as_ref())
    }

    fn preceding_click_snap_for_index(&self, idx: usize) -> Option<&RecordedControlSnap> {
        if let Some(RecordedStepKind::TypeText {
            source_click_id: Some(cid),
            ..
        }) = self.steps.get(idx).map(|s| &s.kind)
            && let Some(snap) = self.snap_for_click_id(*cid)
        {
            return Some(snap);
        }
        if idx == 0 {
            return None;
        }
        let prev = self.steps.get(idx - 1)?;
        match prev.kind {
            RecordedStepKind::Click { .. } => prev.snap.as_ref(),
            _ => None,
        }
    }

    fn is_typing_into_password_field(&self) -> bool {
        if let Some(cid) = self.active_focus_click_id
            && (self.password_click_ids.contains(&cid)
                || self.snap_for_click_id(cid).is_some_and(|s| s.is_password))
        {
            return true;
        }
        let Some(last) = self.steps.last() else {
            return false;
        };
        match &last.kind {
            RecordedStepKind::Click { .. } => last.snap.as_ref().is_some_and(|s| s.is_password),
            RecordedStepKind::TypeText {
                redacted_literal,
                source_click_id,
                ..
            } => {
                *redacted_literal
                    || source_click_id.is_some_and(|cid| {
                        self.password_click_ids.contains(&cid)
                            || self.snap_for_click_id(cid).is_some_and(|s| s.is_password)
                    })
                    || self
                        .preceding_click_snap_for_index(self.steps.len().saturating_sub(1))
                        .is_some_and(|s| s.is_password)
            }
            _ => false,
        }
    }

    /// Records a human mouse-down event at remote coordinates `(x, y)`.
    /// Returns `Some(step_id)` when a new click step was created and the caller should fire an
    /// asynchronous `UiInspectScope::Point` snap; returns `None` if coalesced into a double-click
    /// or rejected due to `MAX_PLAYBOOK_STEPS`.
    pub fn record_mouse_down(&mut self, x: i32, y: i32, button: MouseButton) -> Option<u64> {
        let now_ms = self.elapsed_ms();
        self.record_mouse_down_at(x, y, button, now_ms)
    }

    pub fn record_mouse_down_at(
        &mut self,
        x: i32,
        y: i32,
        button: MouseButton,
        now_ms: u64,
    ) -> Option<u64> {
        // Coalesce rapid left-clicks in place into a single double-click step.
        if button == MouseButton::Left
            && let Some(last) = self.steps.last_mut()
            && let RecordedStepKind::Click {
                x: px,
                y: py,
                button: MouseButton::Left,
                double_click,
            } = &mut last.kind
            && !*double_click
            && now_ms.saturating_sub(last.timestamp_ms) <= DOUBLE_CLICK_MAX_MS
            && (x - *px).abs() <= DOUBLE_CLICK_MAX_DELTA_PX
            && (y - *py).abs() <= DOUBLE_CLICK_MAX_DELTA_PX
        {
            *double_click = true;
            last.timestamp_ms = now_ms;
            let prev_id = last.id;
            self.active_mouse_down = Some(PendingMousePress {
                step_id: prev_id,
                x: *px,
                y: *py,
                button,
            });
            self.active_focus_click_id = Some(prev_id);
            return None;
        }

        if !self.can_push_new_step() {
            // Clear stale press & focus so a rejected click can never retroactively drag an old
            // step or bind subsequent keystrokes to a different previous field.
            self.active_mouse_down = None;
            self.active_focus_click_id = None;
            return None;
        }
        self.update_prev_step_delay(now_ms);
        let id = self.alloc_id();
        self.steps.push(RecordedStep {
            id,
            kind: RecordedStepKind::Click {
                x,
                y,
                button,
                double_click: false,
            },
            snap: None,
            use_semantic: false,
            param: None,
            delay_after_ms: DEFAULT_RECORDED_DELAY_MS,
            timestamp_ms: now_ms,
        });
        self.active_mouse_down = Some(PendingMousePress {
            step_id: id,
            x,
            y,
            button,
        });
        self.active_focus_click_id = (button == MouseButton::Left).then_some(id);
        Some(id)
    }

    /// Finalizes a mouse press; upgrades a left-button press into a `Drag` if the cursor moved
    /// more than `DRAG_MIN_DELTA_PX` pixels before release (clearing any attached click snap).
    pub fn record_mouse_up(&mut self, x: i32, y: i32, button: MouseButton) {
        let Some(press) = self.active_mouse_down.take_if(|p| p.button == button) else {
            return;
        };
        let moved =
            (x - press.x).abs() > DRAG_MIN_DELTA_PX || (y - press.y).abs() > DRAG_MIN_DELTA_PX;
        if button == MouseButton::Left
            && moved
            && let Some(step) = self.steps.iter_mut().find(|s| s.id == press.step_id)
        {
            step.kind = RecordedStepKind::Drag {
                from_x: press.x,
                from_y: press.y,
                to_x: x,
                to_y: y,
            };
            step.snap = None;
            step.use_semantic = false;
            if self.active_focus_click_id == Some(press.step_id) {
                self.active_focus_click_id = None;
            }
        }
    }

    /// Attaches an asynchronously resolved `UiInspectScope::Point` control snapshot to a recorded
    /// click step. If the control is a password/PIN field, unconditionally wipes any literal text
    /// typed in ANY `TypeText` step bound to `step_id` (even across `Ctrl+A`/Backspace, reordering,
    /// or deletion of the click step) and locks it to a `secret: true` parameter.
    pub fn attach_uia_snap(&mut self, step_id: u64, snap: RecordedControlSnap) -> bool {
        let is_pwd = snap.is_password;
        let has_id = snap.has_semantic_identity();
        let snap_hint = (!snap.name.trim().is_empty()).then(|| snap.name.clone());

        if is_pwd {
            self.password_click_ids.insert(step_id);
        }

        let mut attached = false;
        let click_idx = self.steps.iter().position(|s| s.id == step_id);
        if let Some(idx) = click_idx
            && matches!(self.steps[idx].kind, RecordedStepKind::Click { .. })
        {
            self.steps[idx].snap = Some(snap);
            self.steps[idx].use_semantic = has_id;
            attached = true;
        }

        // Retroactively redact EVERY `TypeText` step associated with `step_id` (via `source_click_id`
        // OR immediately following `click_idx`), even if the click step was deleted or reordered!
        if is_pwd {
            let target_indices: Vec<usize> = self
                .steps
                .iter()
                .enumerate()
                .filter_map(|(ix, s)| match s.kind {
                    RecordedStepKind::TypeText {
                        source_click_id, ..
                    } if source_click_id == Some(step_id)
                        || click_idx.is_some_and(|ci| ix == ci + 1 && source_click_id.is_none()) =>
                    {
                        Some(ix)
                    }
                    _ => None,
                })
                .collect();

            for t_ix in target_indices {
                let suggested = self.suggest_unique_param_name(snap_hint.as_deref(), "password");
                if let Some(target_step) = self.steps.get_mut(t_ix) {
                    if let RecordedStepKind::TypeText {
                        text,
                        redacted_literal,
                        ..
                    } = &mut target_step.kind
                    {
                        text.clear();
                        *redacted_literal = true;
                    }
                    let existing_name = target_step
                        .param
                        .as_ref()
                        .map(|p| p.param_name.clone())
                        .filter(|n| is_valid_param_name(n))
                        .unwrap_or(suggested);
                    target_step.param = Some(RecordedStepParamConfig {
                        enabled: true,
                        param_name: existing_name,
                        default_value: String::new(),
                        required: true,
                        secret: true,
                    });
                    attached = true;
                }
            }
        }

        attached
    }

    /// Records a single human keyboard key-down event (coalescing contiguous typing, folding
    /// `Backspace` and `Enter` submit, preserving `Shift` on nav/function keys, and capturing
    /// modifier hotkeys cleanly).
    pub fn record_key_press(
        &mut self,
        key_name: &str,
        text_char: Option<char>,
        ctrl: bool,
        alt: bool,
        shift: bool,
        win: bool,
    ) {
        let now_ms = self.elapsed_ms();
        self.record_key_press_at(key_name, text_char, ctrl, alt, shift, win, now_ms);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn record_key_press_at(
        &mut self,
        key_name: &str,
        text_char: Option<char>,
        ctrl: bool,
        alt: bool,
        shift: bool,
        win: bool,
        now_ms: u64,
    ) {
        let trimmed = key_name.trim();
        let lower = trimmed.to_ascii_lowercase();
        if is_bare_modifier_key(&lower) {
            return;
        }

        // Modifier chords (Ctrl+*, Alt+*, Win+*) -> Hotkey step
        if ctrl || alt || win {
            let Some(canon_key) = canonical_key_name(trimmed) else {
                return;
            };
            // Preserve `active_focus_click_id` across intra-field editing shortcuts (Ctrl+A/C/V/X/Z/Y
            // or Ctrl+Backspace/Delete/Arrows), but clear it on window/app switches (Alt+*, Win+*).
            let preserves_field_focus = ctrl
                && !alt
                && !win
                && matches!(
                    canon_key.to_ascii_lowercase().as_str(),
                    "a" | "c"
                        | "v"
                        | "x"
                        | "z"
                        | "y"
                        | "backspace"
                        | "delete"
                        | "left"
                        | "right"
                        | "home"
                        | "end"
                );
            if !preserves_field_focus {
                self.active_focus_click_id = None;
            }
            let mut keys = Vec::new();
            if ctrl {
                keys.push("Ctrl".to_string());
            }
            if alt {
                keys.push("Alt".to_string());
            }
            if shift {
                keys.push("Shift".to_string());
            }
            if win {
                keys.push("Win".to_string());
            }
            keys.push(canon_key);
            self.push_hotkey_step(keys, now_ms);
            return;
        }

        // Backspace folds into an open non-submitted TypeText step (keeps field focus)
        if matches!(lower.as_str(), "backspace" | "bs") {
            if let Some(last) = self.steps.last_mut()
                && let RecordedStepKind::TypeText {
                    text,
                    submit,
                    method,
                    redacted_literal,
                    ..
                } = &mut last.kind
                && !*submit
                && *method == TypeMethod::Keys
            {
                if !*redacted_literal {
                    text.pop();
                    last.timestamp_ms = now_ms;
                    if text.is_empty() && !last.param.as_ref().is_some_and(|p| p.enabled) {
                        self.steps.pop();
                        if self.steps.len() < MAX_PLAYBOOK_STEPS {
                            self.limit_reached = false;
                        }
                    }
                }
                return;
            }
            self.push_press_key_step("Backspace".into(), now_ms);
            return;
        }

        // Enter / Shift+Enter folds into an open non-submitted TypeText step
        if matches!(lower.as_str(), "enter" | "return") {
            if let Some(last) = self.steps.last_mut()
                && let RecordedStepKind::TypeText {
                    text,
                    submit,
                    method,
                    redacted_literal,
                    ..
                } = &mut last.kind
                && !*submit
                && *method == TypeMethod::Keys
            {
                if shift {
                    if !*redacted_literal && text.chars().count() < MAX_RECORDED_TYPED_CHARS {
                        text.push('\n');
                        last.timestamp_ms = now_ms;
                    }
                } else {
                    *submit = true;
                    last.timestamp_ms = now_ms;
                    self.active_focus_click_id = None;
                }
                return;
            }
            if shift {
                self.push_hotkey_step(vec!["Shift".into(), "Enter".into()], now_ms);
            } else {
                self.active_focus_click_id = None;
                self.push_press_key_step("Enter".into(), now_ms);
            }
            return;
        }

        // Printable text character -> coalesce into TypeText step
        if let Some(ch) = text_char
            && !ch.is_control()
        {
            self.append_typed_char(ch, now_ms);
            return;
        }

        // Non-printable navigation / function key (Tab, Escape, Delete, F1..F12, Arrows...)
        if let Some(canon_key) = canonical_key_name(trimmed) {
            let preserves_field_focus = matches!(
                canon_key.as_str(),
                "Delete" | "Insert" | "Left" | "Right" | "Up" | "Down" | "Home" | "End"
            );
            if !preserves_field_focus {
                self.active_focus_click_id = None;
            }
            if shift {
                self.push_hotkey_step(vec!["Shift".into(), canon_key], now_ms);
            } else {
                self.push_press_key_step(canon_key, now_ms);
            }
        }
    }

    fn append_typed_char(&mut self, ch: char, now_ms: u64) {
        let is_pwd = self.is_typing_into_password_field();
        let focus_cid = self.active_focus_click_id;
        let can_coalesce = self.steps.last().is_some_and(|last| {
            matches!(
                last.kind,
                RecordedStepKind::TypeText {
                    submit: false,
                    method: TypeMethod::Keys,
                    ..
                }
            )
        });

        if can_coalesce {
            if let Some(last) = self.steps.last_mut()
                && let RecordedStepKind::TypeText {
                    text,
                    redacted_literal,
                    source_click_id,
                    ..
                } = &mut last.kind
            {
                if source_click_id.is_none() {
                    *source_click_id = focus_cid;
                }
                if is_pwd || *redacted_literal {
                    text.clear();
                    *redacted_literal = true;
                } else if text.chars().count() < MAX_RECORDED_TYPED_CHARS {
                    text.push(ch);
                }
                last.timestamp_ms = now_ms;
            }
            return;
        }

        if !self.can_push_new_step() {
            return;
        }
        let hint = focus_cid
            .and_then(|cid| self.snap_for_click_id(cid))
            .or_else(|| self.steps.last().and_then(|s| s.snap.as_ref()))
            .map(|snap| snap.name.as_str())
            .filter(|s| !s.trim().is_empty())
            .map(String::from);
        let param = if is_pwd {
            Some(RecordedStepParamConfig {
                enabled: true,
                param_name: self.suggest_unique_param_name(hint.as_deref(), "password"),
                default_value: String::new(),
                required: true,
                secret: true,
            })
        } else {
            None
        };
        self.update_prev_step_delay(now_ms);
        let id = self.alloc_id();
        self.steps.push(RecordedStep {
            id,
            kind: RecordedStepKind::TypeText {
                text: if is_pwd {
                    String::new()
                } else {
                    ch.to_string()
                },
                submit: false,
                method: TypeMethod::Keys,
                restore_clipboard: false,
                redacted_literal: is_pwd,
                source_click_id: focus_cid,
            },
            snap: None,
            use_semantic: false,
            param,
            delay_after_ms: DEFAULT_RECORDED_DELAY_MS,
            timestamp_ms: now_ms,
        });
    }

    /// Records a Windows Key Deck or explicit hotkey invocation.
    pub fn record_hotkey(&mut self, keys: &[&str]) {
        let now_ms = self.elapsed_ms();
        let cleaned: Vec<String> = keys.iter().filter_map(|k| canonical_key_name(k)).collect();
        if cleaned.is_empty() {
            return;
        }
        self.active_focus_click_id = None;
        if cleaned.len() == 1 {
            self.push_press_key_step(cleaned[0].clone(), now_ms);
        } else {
            self.push_hotkey_step(cleaned, now_ms);
        }
    }

    /// Records an Instant Paste or explicit Type Text injection from the Controls sidebar.
    pub fn record_text_injection(
        &mut self,
        text: &str,
        submit: bool,
        method: TypeMethod,
        restore_clipboard: bool,
    ) {
        if text.is_empty() {
            return;
        }
        let now_ms = self.elapsed_ms();
        if !self.can_push_new_step() {
            return;
        }
        let is_pwd = self.is_typing_into_password_field();
        let focus_cid = self.active_focus_click_id;
        let hint = focus_cid
            .and_then(|cid| self.snap_for_click_id(cid))
            .or_else(|| self.steps.last().and_then(|s| s.snap.as_ref()))
            .map(|snap| snap.name.as_str())
            .filter(|s| !s.trim().is_empty())
            .map(String::from);
        let param = if is_pwd {
            Some(RecordedStepParamConfig {
                enabled: true,
                param_name: self.suggest_unique_param_name(hint.as_deref(), "password"),
                default_value: String::new(),
                required: true,
                secret: true,
            })
        } else {
            None
        };
        let bounded: String = if is_pwd {
            String::new()
        } else {
            text.chars().take(MAX_RECORDED_TYPED_CHARS).collect()
        };
        if submit {
            self.active_focus_click_id = None;
        }
        self.update_prev_step_delay(now_ms);
        let id = self.alloc_id();
        self.steps.push(RecordedStep {
            id,
            kind: RecordedStepKind::TypeText {
                text: bounded,
                submit,
                method,
                restore_clipboard: method == TypeMethod::Paste && restore_clipboard,
                redacted_literal: is_pwd,
                source_click_id: focus_cid,
            },
            snap: None,
            use_semantic: false,
            param,
            delay_after_ms: DEFAULT_RECORDED_DELAY_MS,
            timestamp_ms: now_ms,
        });
    }

    fn push_press_key_step(&mut self, key: String, now_ms: u64) {
        if !self.can_push_new_step() {
            return;
        }
        self.update_prev_step_delay(now_ms);
        let id = self.alloc_id();
        self.steps.push(RecordedStep {
            id,
            kind: RecordedStepKind::PressKey { key },
            snap: None,
            use_semantic: false,
            param: None,
            delay_after_ms: DEFAULT_RECORDED_DELAY_MS,
            timestamp_ms: now_ms,
        });
    }

    fn push_hotkey_step(&mut self, keys: Vec<String>, now_ms: u64) {
        if keys.is_empty() || !self.can_push_new_step() {
            return;
        }
        self.update_prev_step_delay(now_ms);
        let id = self.alloc_id();
        self.steps.push(RecordedStep {
            id,
            kind: RecordedStepKind::Hotkey { keys },
            snap: None,
            use_semantic: false,
            param: None,
            delay_after_ms: DEFAULT_RECORDED_DELAY_MS,
            timestamp_ms: now_ms,
        });
    }

    // ==================== Review & Parameterize Mutations ====================

    pub fn toggle_step_semantic(&mut self, step_id: u64) {
        if let Some(step) = self.steps.iter_mut().find(|s| s.id == step_id)
            && matches!(step.kind, RecordedStepKind::Click { .. })
            && step
                .snap
                .as_ref()
                .is_some_and(RecordedControlSnap::has_semantic_identity)
        {
            step.use_semantic = !step.use_semantic;
        }
    }

    /// Toggles `{{param}}` parameterization on a `TypeText` step (always staying enabled & secret
    /// when `redacted_literal == true` so passwords cannot be accidentally unmasked).
    pub fn toggle_step_param(&mut self, step_id: u64) -> Option<&RecordedStepParamConfig> {
        let idx = self.steps.iter().position(|s| s.id == step_id)?;
        let (literal_text, is_redacted) = match &self.steps[idx].kind {
            RecordedStepKind::TypeText {
                text,
                redacted_literal,
                ..
            } => (text.clone(), *redacted_literal),
            _ => return None,
        };
        if is_redacted {
            if self.steps[idx].param.is_none() {
                let pname = self.suggest_unique_param_name(None, "password");
                self.steps[idx].param = Some(RecordedStepParamConfig {
                    enabled: true,
                    param_name: pname,
                    default_value: String::new(),
                    required: true,
                    secret: true,
                });
            } else if let Some(ref mut p) = self.steps[idx].param {
                p.enabled = true;
                p.secret = true;
                p.required = true;
                p.default_value.clear();
            }
            return self.steps[idx].param.as_ref();
        }

        if let Some(ref mut p) = self.steps[idx].param {
            p.enabled = !p.enabled;
            return self.steps[idx].param.as_ref();
        }

        let hint = self
            .preceding_click_snap_for_index(idx)
            .map(|snap| snap.name.as_str())
            .filter(|s| !s.trim().is_empty())
            .map(String::from);
        let pname = self.suggest_unique_param_name(hint.as_deref(), "input");
        self.steps[idx].param = Some(RecordedStepParamConfig {
            enabled: true,
            param_name: pname,
            default_value: literal_text,
            required: true,
            secret: false,
        });
        self.steps[idx].param.as_ref()
    }

    pub fn update_step_param(
        &mut self,
        step_id: u64,
        param_name: String,
        default_value: String,
        required: bool,
        secret: bool,
    ) {
        if let Some(step) = self.steps.iter_mut().find(|s| s.id == step_id) {
            let force_secret = matches!(
                step.kind,
                RecordedStepKind::TypeText {
                    redacted_literal: true,
                    ..
                }
            );
            let effective_secret = secret || force_secret;
            let cleaned_default = if effective_secret {
                String::new()
            } else {
                default_value
            };
            step.param = Some(RecordedStepParamConfig {
                enabled: true,
                param_name: param_name.trim().to_string(),
                default_value: cleaned_default,
                required: if force_secret { true } else { required },
                secret: effective_secret,
            });
        }
    }

    pub fn move_step_up(&mut self, index: usize) {
        if index > 0 && index < self.steps.len() {
            self.steps.swap(index - 1, index);
        }
    }

    pub fn move_step_down(&mut self, index: usize) {
        if index + 1 < self.steps.len() {
            self.steps.swap(index, index + 1);
        }
    }

    pub fn delete_step(&mut self, index: usize) {
        if index < self.steps.len() {
            let removed = self.steps.remove(index);
            if self.active_focus_click_id == Some(removed.id) {
                self.active_focus_click_id = None;
            }
            if self.steps.len() < MAX_PLAYBOOK_STEPS {
                self.limit_reached = false;
            }
        }
    }

    /// Detects any enabled parameter name that also appears literally as `{{param_name}}` inside a
    /// non-parameterized step's literal text or snapped UIA control name (which would also be
    /// interpolated at Playbook execution time).
    pub fn literal_template_collisions(&self) -> Vec<String> {
        let active_params: HashSet<String> = self
            .steps
            .iter()
            .filter_map(|s| s.param.as_ref())
            .filter(|p| p.enabled)
            .map(|p| p.param_name.trim().to_string())
            .filter(|n| is_valid_param_name(n))
            .collect();
        if active_params.is_empty() {
            return Vec::new();
        }
        let mut collisions = Vec::new();
        let mut seen = HashSet::new();
        for step in &self.steps {
            if let RecordedStepKind::TypeText {
                ref text,
                redacted_literal: false,
                ..
            } = step.kind
                && !step.param.as_ref().is_some_and(|p| p.enabled)
            {
                for tok in extract_template_placeholders(text) {
                    if active_params.contains(&tok) && seen.insert(tok.clone()) {
                        collisions.push(tok);
                    }
                }
            }
            if step.use_semantic
                && let Some(ref snap) = step.snap
            {
                for tok in extract_template_placeholders(&snap.name) {
                    if active_params.contains(&tok) && seen.insert(tok.clone()) {
                        collisions.push(tok);
                    }
                }
            }
        }
        collisions
    }

    // ==================== Playbook Compilation ====================

    /// Compiles recorded steps into a validated [`UpsertPlaybookInput`] (`ActionSequence`),
    /// merging snapped text-input clicks + subsequent typing into atomic `type_element` steps,
    /// preserving `fallbackX`/`fallbackY` coordinates, and deduplicating `{{param}}` definitions.
    pub fn compile_to_upsert_input(
        &self,
        name: String,
        description: Option<String>,
        host_id: Option<String>,
        pause_before_submit: bool,
    ) -> Result<UpsertPlaybookInput, String> {
        let trimmed_name = name.trim().to_string();
        if trimmed_name.is_empty() {
            return Err("Playbook name is required.".into());
        }
        if self.steps.is_empty() {
            return Err("Record at least 1 step before saving a playbook.".into());
        }

        let mut out_steps: Vec<ActionSequenceStepInput> = Vec::new();
        let mut params: Vec<PlaybookParam> = Vec::new();
        let mut param_index: HashMap<String, usize> = HashMap::new();

        let register_param = |cfg: &RecordedStepParamConfig,
                              params: &mut Vec<PlaybookParam>,
                              param_index: &mut HashMap<String, usize>|
         -> Result<String, String> {
            let pname = cfg.param_name.trim().to_string();
            if !is_valid_param_name(&pname) {
                return Err(format!(
                    "Invalid parameter name \"{pname}\": use 1-48 ASCII letters, digits, '-' or '_' (starting with a letter or '_')."
                ));
            }
            if let Some(&existing_ix) = param_index.get(&pname) {
                let existing = &mut params[existing_ix];
                if cfg.secret {
                    existing.secret = true;
                    existing.default_value = None;
                }
                if cfg.required {
                    existing.required = true;
                }
            } else {
                let default_value = if cfg.secret || cfg.default_value.is_empty() {
                    None
                } else {
                    Some(cfg.default_value.clone())
                };
                let label = pname.replace(['_', '-'], " ");
                param_index.insert(pname.clone(), params.len());
                params.push(PlaybookParam {
                    name: pname.clone(),
                    label: Some(label),
                    description: None,
                    default_value,
                    required: cfg.required,
                    secret: cfg.secret,
                });
            }
            Ok(format!("{{{{{pname}}}}}"))
        };

        let mut i = 0usize;
        while i < self.steps.len() {
            let step = &self.steps[i];
            // Merge snapped left-click on an input control + immediately following TypeText into
            // a single atomic `type_element` step with coordinate fallback!
            if let RecordedStepKind::Click {
                x,
                y,
                button: MouseButton::Left,
                double_click: false,
            } = step.kind
                && step.use_semantic
                && let Some(ref snap) = step.snap
                && snap.has_semantic_identity()
                && snap.is_text_input_role()
                && let Some(next_step) = self.steps.get(i + 1)
                && let RecordedStepKind::TypeText {
                    ref text,
                    submit,
                    method,
                    restore_clipboard,
                    redacted_literal,
                    ..
                } = next_step.kind
            {
                let payload_text = resolve_type_step_text(
                    text,
                    redacted_literal,
                    next_step.param.as_ref(),
                    &mut |cfg| register_param(cfg, &mut params, &mut param_index),
                )?;
                let mut args = HashMap::new();
                args.insert("role".into(), json!(snap.role));
                if !snap.name.is_empty() {
                    args.insert("name".into(), json!(snap.name));
                }
                if let Some(ref aid) = snap.automation_id {
                    args.insert("automationId".into(), json!(aid));
                }
                args.insert("fallbackX".into(), json!(x));
                args.insert("fallbackY".into(), json!(y));
                args.insert("text".into(), json!(payload_text));
                if submit {
                    args.insert("submit".into(), json!(true));
                }
                if method == TypeMethod::Paste {
                    args.insert("method".into(), json!("paste"));
                    if restore_clipboard {
                        args.insert("restoreClipboard".into(), json!(true));
                    }
                }
                out_steps.push(ActionSequenceStepInput {
                    action: "type_element".into(),
                    tool: None,
                    args: Some(args),
                    arguments: None,
                    delay_after_ms: Some(next_step.delay_after_ms),
                    extra: HashMap::new(),
                });
                i += 2;
                continue;
            }

            match &step.kind {
                RecordedStepKind::Click {
                    x,
                    y,
                    button,
                    double_click,
                } => {
                    if step.use_semantic
                        && let Some(ref snap) = step.snap
                        && snap.has_semantic_identity()
                    {
                        let mut args = HashMap::new();
                        args.insert("role".into(), json!(snap.role));
                        if !snap.name.is_empty() {
                            args.insert("name".into(), json!(snap.name));
                        }
                        if let Some(ref aid) = snap.automation_id {
                            args.insert("automationId".into(), json!(aid));
                        }
                        args.insert("fallbackX".into(), json!(*x));
                        args.insert("fallbackY".into(), json!(*y));
                        if *double_click {
                            args.insert("doubleClick".into(), json!(true));
                        } else if *button != MouseButton::Left {
                            args.insert("button".into(), json!(button_to_str(*button)));
                        }
                        out_steps.push(ActionSequenceStepInput {
                            action: "click_element".into(),
                            tool: None,
                            args: Some(args),
                            arguments: None,
                            delay_after_ms: Some(step.delay_after_ms),
                            extra: HashMap::new(),
                        });
                    } else if *double_click {
                        let mut args = HashMap::new();
                        args.insert("x".into(), json!(*x));
                        args.insert("y".into(), json!(*y));
                        out_steps.push(ActionSequenceStepInput {
                            action: "double_click".into(),
                            tool: None,
                            args: Some(args),
                            arguments: None,
                            delay_after_ms: Some(step.delay_after_ms),
                            extra: HashMap::new(),
                        });
                    } else if *button == MouseButton::Right {
                        let mut args = HashMap::new();
                        args.insert("x".into(), json!(*x));
                        args.insert("y".into(), json!(*y));
                        out_steps.push(ActionSequenceStepInput {
                            action: "right_click".into(),
                            tool: None,
                            args: Some(args),
                            arguments: None,
                            delay_after_ms: Some(step.delay_after_ms),
                            extra: HashMap::new(),
                        });
                    } else {
                        let mut args = HashMap::new();
                        args.insert("x".into(), json!(*x));
                        args.insert("y".into(), json!(*y));
                        if *button == MouseButton::Middle {
                            args.insert("button".into(), json!("middle"));
                        }
                        out_steps.push(ActionSequenceStepInput {
                            action: "click".into(),
                            tool: None,
                            args: Some(args),
                            arguments: None,
                            delay_after_ms: Some(step.delay_after_ms),
                            extra: HashMap::new(),
                        });
                    }
                }
                RecordedStepKind::Drag {
                    from_x,
                    from_y,
                    to_x,
                    to_y,
                } => {
                    let mut args = HashMap::new();
                    args.insert("fromX".into(), json!(*from_x));
                    args.insert("fromY".into(), json!(*from_y));
                    args.insert("toX".into(), json!(*to_x));
                    args.insert("toY".into(), json!(*to_y));
                    out_steps.push(ActionSequenceStepInput {
                        action: "drag".into(),
                        tool: None,
                        args: Some(args),
                        arguments: None,
                        delay_after_ms: Some(step.delay_after_ms),
                        extra: HashMap::new(),
                    });
                }
                RecordedStepKind::TypeText {
                    text,
                    submit,
                    method,
                    restore_clipboard,
                    redacted_literal,
                    ..
                } => {
                    let payload_text = resolve_type_step_text(
                        text,
                        *redacted_literal,
                        step.param.as_ref(),
                        &mut |cfg| register_param(cfg, &mut params, &mut param_index),
                    )?;
                    let mut args = HashMap::new();
                    args.insert("text".into(), json!(payload_text));
                    if *submit {
                        args.insert("submit".into(), json!(true));
                    }
                    let act_name = if *method == TypeMethod::Paste {
                        if *restore_clipboard {
                            args.insert("restoreClipboard".into(), json!(true));
                        }
                        "paste"
                    } else {
                        "type_text"
                    };
                    out_steps.push(ActionSequenceStepInput {
                        action: act_name.into(),
                        tool: None,
                        args: Some(args),
                        arguments: None,
                        delay_after_ms: Some(step.delay_after_ms),
                        extra: HashMap::new(),
                    });
                }
                RecordedStepKind::PressKey { key } => {
                    let mut args = HashMap::new();
                    args.insert("key".into(), json!(key));
                    out_steps.push(ActionSequenceStepInput {
                        action: "press_key".into(),
                        tool: None,
                        args: Some(args),
                        arguments: None,
                        delay_after_ms: Some(step.delay_after_ms),
                        extra: HashMap::new(),
                    });
                }
                RecordedStepKind::Hotkey { keys } => {
                    let mut args = HashMap::new();
                    args.insert(
                        "keys".into(),
                        Value::Array(keys.iter().cloned().map(Value::String).collect()),
                    );
                    out_steps.push(ActionSequenceStepInput {
                        action: "hotkey".into(),
                        tool: None,
                        args: Some(args),
                        arguments: None,
                        delay_after_ms: Some(step.delay_after_ms),
                        extra: HashMap::new(),
                    });
                }
            }
            i += 1;
        }

        if out_steps.is_empty() {
            return Err("No executable steps remained after compilation.".into());
        }
        if out_steps.len() > MAX_PLAYBOOK_STEPS {
            return Err(format!(
                "Recorded workflow has {} steps, exceeding the maximum of {MAX_PLAYBOOK_STEPS}.",
                out_steps.len()
            ));
        }

        Ok(UpsertPlaybookInput {
            id: None,
            name: trimmed_name,
            description,
            host_id,
            tags: vec!["recorded".into()],
            params,
            kind: PlaybookKind::ActionSequence {
                steps: out_steps,
                pause_before_submit,
                settle_ms: Some(250),
            },
        })
    }
}

fn resolve_type_step_text<F>(
    literal: &str,
    redacted_literal: bool,
    param: Option<&RecordedStepParamConfig>,
    register: &mut F,
) -> Result<String, String>
where
    F: FnMut(&RecordedStepParamConfig) -> Result<String, String>,
{
    if redacted_literal {
        // Defense in depth: NEVER allow a redacted password step to lose `secret: true`,
        // `required: true`, or carry a default value even if mutated out-of-band.
        let sanitized = match param {
            Some(cfg) => RecordedStepParamConfig {
                enabled: true,
                param_name: cfg.param_name.clone(),
                default_value: String::new(),
                required: true,
                secret: true,
            },
            None => RecordedStepParamConfig {
                enabled: true,
                param_name: "password".into(),
                default_value: String::new(),
                required: true,
                secret: true,
            },
        };
        return register(&sanitized);
    }
    if let Some(cfg) = param
        && cfg.enabled
    {
        return register(cfg);
    }
    Ok(literal.to_string())
}

fn button_to_str(button: MouseButton) -> &'static str {
    match button {
        MouseButton::Left => "left",
        MouseButton::Right => "right",
        MouseButton::Middle => "middle",
    }
}

fn is_bare_modifier_key(lower: &str) -> bool {
    matches!(
        lower,
        "shift"
            | "shiftleft"
            | "shiftright"
            | "control"
            | "ctrl"
            | "controlleft"
            | "controlright"
            | "alt"
            | "altleft"
            | "altright"
            | "altgr"
            | "win"
            | "super"
            | "meta"
            | "metaleft"
            | "metaright"
            | "superleft"
            | "superright"
            | "windows"
            | "capslock"
            | "numlock"
            | "scrolllock"
    )
}

fn canonical_key_name(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower: String = trimmed
        .to_ascii_lowercase()
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '_' && *c != '-')
        .collect();
    let mapped = match lower.as_str() {
        "ctrl" | "control" | "controlleft" | "controlright" | "ctrll" | "ctrlr" => "Ctrl",
        "alt" | "altleft" | "altright" | "altl" | "altr" | "altgr" => "Alt",
        "shift" | "shiftleft" | "shiftright" | "shiftl" | "shiftr" => "Shift",
        "win" | "windows" | "meta" | "metaleft" | "metaright" | "super" | "superleft"
        | "superright" | "cmd" | "command" => "Win",
        "enter" | "return" => "Enter",
        "tab" => "Tab",
        "backspace" | "bs" => "Backspace",
        "escape" | "esc" => "Escape",
        "delete" | "del" => "Delete",
        "insert" | "ins" => "Insert",
        "home" => "Home",
        "end" => "End",
        "pageup" | "pgup" => "PageUp",
        "pagedown" | "pgdn" => "PageDown",
        "up" | "arrowup" => "Up",
        "down" | "arrowdown" => "Down",
        "left" | "arrowleft" => "Left",
        "right" | "arrowright" => "Right",
        "space" | "spacebar" => "Space",
        "printscreen" | "prtsc" => "PrintScreen",
        "pause" => "Pause",
        "menu" | "contextmenu" => "Menu",
        "f1" => "F1",
        "f2" => "F2",
        "f3" => "F3",
        "f4" => "F4",
        "f5" => "F5",
        "f6" => "F6",
        "f7" => "F7",
        "f8" => "F8",
        "f9" => "F9",
        "f10" => "F10",
        "f11" => "F11",
        "f12" => "F12",
        _ => {
            if resolve_keysym(trimmed).is_some() {
                return Some(trimmed.to_string());
            }
            return None;
        }
    };
    Some(mapped.to_string())
}

/// Converts an X11 keysym (from low-level keyboard grab) into a canonical key name suitable for
/// `PlaybookRecorder::record_key_press`.
pub fn keysym_to_recordable_key_name(ks: u32) -> Option<String> {
    let named = match ks {
        keysym::ENTER | KEYSYM_KP_ENTER => "Enter",
        keysym::TAB => "Tab",
        keysym::BACKSPACE => "Backspace",
        keysym::ESCAPE => "Escape",
        keysym::DELETE => "Delete",
        keysym::INSERT => "Insert",
        keysym::HOME => "Home",
        keysym::END => "End",
        keysym::PAGE_UP => "PageUp",
        keysym::PAGE_DOWN => "PageDown",
        keysym::UP => "Up",
        keysym::DOWN => "Down",
        keysym::LEFT => "Left",
        keysym::RIGHT => "Right",
        keysym::SPACE => "Space",
        keysym::MENU => "Menu",
        keysym::PRINT_SCREEN => "PrintScreen",
        keysym::PAUSE => "Pause",
        keysym::F1 => "F1",
        keysym::F2 => "F2",
        keysym::F3 => "F3",
        keysym::F4 => "F4",
        keysym::F5 => "F5",
        keysym::F6 => "F6",
        keysym::F7 => "F7",
        keysym::F8 => "F8",
        keysym::F9 => "F9",
        keysym::F10 => "F10",
        keysym::F11 => "F11",
        keysym::F12 => "F12",
        keysym::WIN | keysym::SUPER_RIGHT => "Win",
        _ => {
            if (0x21..=0x7e).contains(&ks) {
                let ch = (ks as u8) as char;
                return Some(ch.to_ascii_lowercase().to_string());
            }
            return None;
        }
    };
    Some(named.to_string())
}

fn sanitize_param_slug(raw: &str) -> String {
    let mut out = String::new();
    let mut prev_underscore = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_underscore = false;
        } else if !out.is_empty() && !prev_underscore {
            out.push('_');
            prev_underscore = true;
        }
        if out.len() >= 32 {
            break;
        }
    }
    let trimmed = out.trim_matches('_').to_string();
    if trimmed.is_empty() {
        String::new()
    } else if !trimmed.as_bytes()[0].is_ascii_alphabetic() {
        format!("p_{trimmed}")
    } else {
        trimmed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::playbooks::validate_and_normalize_playbook;

    fn sample_snap(role: &str, name: &str, aid: Option<&str>, is_pwd: bool) -> RecordedControlSnap {
        RecordedControlSnap {
            role: role.into(),
            name: name.into(),
            automation_id: aid.map(String::from),
            is_password: is_pwd,
            rect: UiRect::from_xywh(100, 100, 120, 32),
            window_title: Some("App".into()),
            process_name: Some("app.exe".into()),
        }
    }

    #[test]
    fn coalesces_typing_backspace_enter_double_click_drag_and_hotkeys() {
        let mut rec = PlaybookRecorder::new("sess-1", "host-1");

        // 1. Double-click coalescing (within 500ms and <= 6px)
        let id1 = rec
            .record_mouse_down_at(200, 200, MouseButton::Left, 100)
            .unwrap();
        rec.record_mouse_up(200, 200, MouseButton::Left);
        assert!(
            rec.record_mouse_down_at(203, 202, MouseButton::Left, 320)
                .is_none()
        );
        rec.record_mouse_up(203, 202, MouseButton::Left);
        assert_eq!(rec.steps.len(), 1);
        assert_eq!(rec.steps[0].id, id1);
        assert!(matches!(
            rec.steps[0].kind,
            RecordedStepKind::Click {
                double_click: true,
                ..
            }
        ));

        // 2. Drag detection (> 8px movement before mouse_up) clears any pre-attached snap
        let drag_id = rec
            .record_mouse_down_at(50, 50, MouseButton::Left, 1000)
            .unwrap();
        assert!(rec.attach_uia_snap(drag_id, sample_snap("button", "Tile", None, false)));
        rec.record_mouse_up(300, 180, MouseButton::Left);
        assert_eq!(rec.steps.len(), 2);
        assert_eq!(rec.steps[1].id, drag_id);
        assert!(rec.steps[1].snap.is_none(), "Drag upgrade must clear stale click snap");
        assert!(!rec.steps[1].use_semantic);
        rec.toggle_step_semantic(drag_id);
        assert!(!rec.steps[1].use_semantic, "Drag step must not toggle semantic on");
        assert_eq!(
            rec.steps[1].kind,
            RecordedStepKind::Drag {
                from_x: 50,
                from_y: 50,
                to_x: 300,
                to_y: 180
            }
        );

        // 3. Typing + Backspace + Shift+Enter + Enter submit coalescing
        rec.record_key_press_at("h", Some('H'), false, false, true, false, 1500);
        rec.record_key_press_at("i", Some('i'), false, false, false, false, 1550);
        rec.record_key_press_at("x", Some('x'), false, false, false, false, 1600);
        rec.record_key_press_at("Backspace", None, false, false, false, false, 1650);
        rec.record_key_press_at("Enter", None, false, false, true, false, 1700);
        rec.record_key_press_at("2", Some('2'), false, false, false, false, 1750);
        rec.record_key_press_at("Enter", None, false, false, false, false, 1800);
        assert_eq!(rec.steps.len(), 3);
        assert!(matches!(
            &rec.steps[2].kind,
            RecordedStepKind::TypeText {
                text,
                submit: true,
                method: TypeMethod::Keys,
                redacted_literal: false,
                ..
            } if text == "Hi\n2"
        ));

        // 4. Hotkey capture ignores bare modifiers, preserves Shift+Delete, and maps KP_Enter
        rec.record_key_press_at("Control", None, true, false, false, false, 2000);
        rec.record_key_press_at("r", Some('r'), false, false, false, true, 2100);
        rec.record_key_press_at("Delete", None, false, false, true, false, 2200);
        assert_eq!(rec.steps.len(), 5);
        assert_eq!(
            rec.steps[3].kind,
            RecordedStepKind::Hotkey {
                keys: vec!["Win".into(), "r".into()]
            }
        );
        assert_eq!(
            rec.steps[4].kind,
            RecordedStepKind::Hotkey {
                keys: vec!["Shift".into(), "Delete".into()]
            }
        );
        assert_eq!(keysym_to_recordable_key_name(KEYSYM_KP_ENTER).as_deref(), Some("Enter"));
    }

    #[test]
    fn merges_snapped_edit_click_and_typing_and_auto_masks_password_retroactively() {
        let mut rec = PlaybookRecorder::new("sess-1", "host-1");

        // User clicks password field and types BEFORE async UIA snap arrives!
        let pwd_click_id = rec
            .record_mouse_down_at(300, 220, MouseButton::Left, 100)
            .unwrap();
        rec.record_mouse_up(300, 220, MouseButton::Left);
        rec.record_key_press_at("s", Some('s'), false, false, false, false, 150);
        rec.record_key_press_at("e", Some('e'), false, false, false, false, 180);
        rec.record_key_press_at("c", Some('c'), false, false, false, false, 210);

        // Now the async 600ms Point UIA snap arrives marking the field as is_password = true!
        assert!(rec.attach_uia_snap(
            pwd_click_id,
            sample_snap("edit", "Master Password", Some("PwdBox"), true)
        ));

        // Literal text MUST be wiped immediately and bound to a secret param!
        match &rec.steps[1].kind {
            RecordedStepKind::TypeText {
                text,
                redacted_literal,
                ..
            } => {
                assert!(text.is_empty(), "password literal must be wiped retroactively");
                assert!(*redacted_literal);
            }
            other => panic!("expected TypeText, got {other:?}"),
        }
        let type_step_id = rec.steps[1].id;
        let p = rec.steps[1].param.as_ref().expect("auto secret param");
        assert!(p.enabled && p.secret && p.required);
        assert!(p.default_value.is_empty());
        assert_eq!(p.param_name, "master_password");

        // Attempting to unmask or set a default on a redacted password step MUST fail closed
        rec.toggle_step_param(type_step_id);
        rec.update_step_param(
            type_step_id,
            "master_password".into(),
            "attempt-leak".into(),
            false,
            false,
        );
        let p2 = rec.steps[1].param.as_ref().unwrap();
        assert!(p2.enabled && p2.secret && p2.required && p2.default_value.is_empty());

        // Clicking Submit button + UIA snap
        let btn_id = rec
            .record_mouse_down_at(420, 320, MouseButton::Left, 500)
            .unwrap();
        rec.record_mouse_up(420, 320, MouseButton::Left);
        assert!(rec.attach_uia_snap(
            btn_id,
            sample_snap("button", "Sign In", Some("SignInBtn"), false)
        ));

        // Compile to UpsertPlaybookInput -> merges Click(edit) + TypeText into atomic `type_element`
        let upsert = rec
            .compile_to_upsert_input("Login Flow".into(), None, Some("host-1".into()), true)
            .expect("compile recorded playbook");
        assert_eq!(upsert.params.len(), 1);
        assert!(upsert.params[0].secret);
        assert_eq!(upsert.params[0].default_value, None);

        let validated = validate_and_normalize_playbook(
            upsert,
            "pb-login".into(),
            "2026-01-01T00:00:00Z".into(),
            "2026-01-01T00:00:00Z".into(),
        )
        .expect("compiled playbook must pass validation");
        match validated.kind {
            PlaybookKind::ActionSequence { steps, .. } => {
                assert_eq!(
                    steps.len(),
                    2,
                    "edit click + type must merge into 1 type_element step"
                );
                assert_eq!(steps[0].action, "type_element");
                let a0 = steps[0].args.as_ref().unwrap();
                assert_eq!(a0["automationId"], json!("PwdBox"));
                assert_eq!(a0["fallbackX"], json!(300));
                assert_eq!(a0["fallbackY"], json!(220));
                assert_eq!(a0["text"], json!("{{master_password}}"));

                assert_eq!(steps[1].action, "click_element");
                let a1 = steps[1].args.as_ref().unwrap();
                assert_eq!(a1["name"], json!("Sign In"));
                assert_eq!(a1["fallbackX"], json!(420));
            }
            other => panic!("expected ActionSequence, got {other:?}"),
        }
    }

    #[test]
    fn password_masking_survives_ctrl_a_backspace_reorder_and_click_deletion() {
        // Case A: Click password -> Ctrl+A -> Backspace -> type BEFORE late UIA snap -> delete click -> late snap arrives
        let mut rec = PlaybookRecorder::new("sess-1", "host-1");
        let pwd_id = rec
            .record_mouse_down_at(200, 200, MouseButton::Left, 100)
            .unwrap();
        rec.record_mouse_up(200, 200, MouseButton::Left);
        rec.record_key_press_at("a", Some('a'), true, false, false, false, 150);
        rec.record_key_press_at("Backspace", None, false, false, false, false, 200);
        rec.record_key_press_at("p", Some('p'), false, false, false, false, 250);
        rec.record_key_press_at("w", Some('w'), false, false, false, false, 280);
        // Operator deletes the click step before the late snap lands!
        rec.delete_step(0);
        assert!(rec.attach_uia_snap(
            pwd_id,
            sample_snap("edit", "Password", Some("PwdField"), true)
        ));
        let typed_step = rec
            .steps
            .iter()
            .find(|s| matches!(s.kind, RecordedStepKind::TypeText { .. }))
            .expect("typed step remains");
        match &typed_step.kind {
            RecordedStepKind::TypeText {
                text,
                redacted_literal,
                ..
            } => {
                assert!(text.is_empty(), "password must be wiped across Ctrl+A + click delete");
                assert!(*redacted_literal);
            }
            _ => unreachable!(),
        }

        // Case B: Duplicate parameter name merging across two steps forces secret=true & strips default
        let mut rec2 = PlaybookRecorder::new("sess-1", "host-1");
        rec2.record_text_injection("plain-default", false, TypeMethod::Paste, true);
        rec2.record_text_injection("second-secret", false, TypeMethod::Keys, false);
        let id_a = rec2.steps[0].id;
        let id_b = rec2.steps[1].id;
        rec2.toggle_step_param(id_a);
        rec2.update_step_param(id_a, "token".into(), "plain-default".into(), false, false);
        rec2.toggle_step_param(id_b);
        rec2.update_step_param(id_b, "token".into(), "".into(), true, true);
        let compiled = rec2
            .compile_to_upsert_input("Dup Params".into(), None, None, false)
            .unwrap();
        assert_eq!(compiled.params.len(), 1);
        assert!(compiled.params[0].secret);
        assert!(compiled.params[0].required);
        assert_eq!(compiled.params[0].default_value, None);
        if let PlaybookKind::ActionSequence { steps, .. } = compiled.kind {
            assert_eq!(steps[0].args.as_ref().unwrap()["restoreClipboard"], json!(true));
        }

        // Case C: Literal template collision detection
        let mut rec3 = PlaybookRecorder::new("sess-1", "host-1");
        rec3.record_text_injection("val", false, TypeMethod::Keys, false);
        rec3.record_text_injection("literal {{user}} text", false, TypeMethod::Keys, false);
        let id0 = rec3.steps[0].id;
        rec3.toggle_step_param(id0);
        rec3.update_step_param(id0, "user".into(), "alice".into(), true, false);
        assert_eq!(rec3.literal_template_collisions(), vec!["user".to_string()]);
    }

    #[test]
    fn enforces_max_playbook_steps_cap_backspace_limit_reset_and_coordinate_toggle() {
        let mut rec = PlaybookRecorder::new("sess-1", "host-1");
        for i in 0..(MAX_PLAYBOOK_STEPS - 1) {
            rec.record_mouse_down_at(
                50 + (i as i32) * 20,
                100,
                MouseButton::Left,
                (i as u64 + 1) * 1000,
            );
            rec.record_mouse_up(50 + (i as i32) * 20, 100, MouseButton::Left);
        }
        // Step #24 is a 1-char TypeText; overflow sets limit_reached = true, Backspace pops it & resets limit_reached!
        rec.record_key_press_at("a", Some('a'), false, false, false, false, 30_000);
        assert_eq!(rec.steps.len(), MAX_PLAYBOOK_STEPS);
        assert!(
            rec.record_mouse_down_at(900, 100, MouseButton::Left, 31_000)
                .is_none()
        );
        assert!(rec.limit_reached);
        rec.record_key_press_at("Backspace", None, false, false, false, false, 31_200);
        assert_eq!(rec.steps.len(), MAX_PLAYBOOK_STEPS - 1);
        assert!(!rec.limit_reached, "Backspace popping step #24 must reset limit_reached");

        // Re-fill to 24 and test semantic toggle -> raw coordinates
        rec.record_mouse_down_at(900, 100, MouseButton::Left, 32_000);
        rec.record_mouse_up(900, 100, MouseButton::Left);
        assert_eq!(rec.steps.len(), MAX_PLAYBOOK_STEPS);

        let first_id = rec.steps[0].id;
        rec.attach_uia_snap(first_id, sample_snap("button", "OK", None, false));
        assert!(rec.steps[0].use_semantic);
        rec.toggle_step_semantic(first_id);
        assert!(!rec.steps[0].use_semantic);

        let upsert = rec
            .compile_to_upsert_input("Long Flow".into(), None, None, false)
            .unwrap();
        match upsert.kind {
            PlaybookKind::ActionSequence { steps, .. } => {
                assert_eq!(steps.len(), MAX_PLAYBOOK_STEPS);
                assert_eq!(steps[0].action, "click");
            }
            _ => panic!("expected ActionSequence"),
        }
    }
}
