use crate::store::config::is_valid_host_id;
use crate::types::{ActionSequenceStepInput, AutonomyMode, Playbook, PlaybookKind, PlaybookParam};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

pub const MAX_PLAYBOOKS: usize = 128;
pub const MAX_PLAYBOOK_NAME_CHARS: usize = 120;
pub const MAX_PLAYBOOK_DESC_CHARS: usize = 500;
pub const MAX_PLAYBOOK_PROMPT_BYTES: usize = 16 * 1024;
pub const MAX_PLAYBOOK_SEQUENCE_BYTES: usize = 64 * 1024;
pub const MAX_PLAYBOOK_PARAMS: usize = 16;
pub const MAX_PLAYBOOK_PARAM_VALUE_BYTES: usize = 4 * 1024;
pub const MAX_PLAYBOOK_STEPS: usize = 24;
/// Single-turn MCP / REST `desktop_action_sequence` cap (kept at 8 steps per turn so agents
/// receive frequent visual checkpoints; saved `ActionSequence` Playbooks allow up to 24 steps).
pub const MAX_SINGLE_TURN_SEQUENCE_STEPS: usize = 8;
pub const MAX_PLAYBOOK_AGENT_STEPS: u32 = 50;
pub const MAX_PLAYBOOK_TAGS: usize = 12;
pub const MAX_JSON_INTERPOLATION_DEPTH: usize = 16;
pub const MAX_RENDERED_PROMPT_BYTES: usize = 64 * 1024;
pub const MAX_RENDERED_SEQUENCE_BYTES: usize = 128 * 1024;

pub const BUILTIN_PLAYBOOK_PREFIX: &str = "builtin-";

#[derive(Debug, Clone)]
pub struct UpsertPlaybookInput {
    pub id: Option<String>,
    pub name: String,
    pub description: Option<String>,
    pub host_id: Option<String>,
    pub tags: Vec<String>,
    pub params: Vec<PlaybookParam>,
    pub kind: PlaybookKind,
}

#[derive(Debug, Clone)]
pub enum RenderedPlaybook {
    Prompt {
        prompt: String,
        autonomy_mode: Option<AutonomyMode>,
        max_steps: Option<u32>,
        /// Safe summary with `secret: true` parameter values masked (`••••`).
        display_summary: String,
    },
    ActionSequence {
        steps: Vec<ActionSequenceStepInput>,
        pause_before_submit: bool,
        settle_ms: Option<u64>,
        /// True when any `secret: true` parameter was substituted into this sequence; callers must
        /// redact `TypeText` / `ClipboardSet` text in HUD, `RecordedAction`, step results, and DVR.
        redact_text_telemetry: bool,
    },
}

/// Validates a playbook identifier (`1..=64` ASCII `[a-zA-Z0-9_-]`, starting with alphanumeric).
pub fn is_valid_playbook_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    if bytes.is_empty() || bytes.len() > 64 {
        return false;
    }
    if !bytes[0].is_ascii_alphanumeric() {
        return false;
    }
    bytes
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || *b == b'-' || *b == b'_')
}

/// Returns `true` if `id` falls in the reserved built-in namespace (`builtin-*`).
pub fn is_builtin_playbook_id(id: &str) -> bool {
    id.starts_with(BUILTIN_PLAYBOOK_PREFIX)
}

/// Validates a template parameter name (`1..=48` ASCII `[a-zA-Z0-9_-]`, starting with letter or `_`).
pub fn is_valid_param_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    if bytes.is_empty() || bytes.len() > 48 {
        return false;
    }
    if !(bytes[0].is_ascii_alphabetic() || bytes[0] == b'_') {
        return false;
    }
    bytes
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || *b == b'-' || *b == b'_')
}

/// Returns `true` if `raw_action` is one of the allowed `execute_action_sequence` step actions.
pub fn is_allowed_sequence_action(raw_action: &str) -> bool {
    let mut normalized = raw_action.trim().to_ascii_lowercase();
    if let Some(stripped) = normalized.strip_prefix("desktop_") {
        normalized = stripped.to_string();
    }
    if normalized == "type" {
        normalized = "type_text".to_string();
    }
    matches!(
        normalized.as_str(),
        "click"
            | "double_click"
            | "right_click"
            | "click_element"
            | "move_mouse"
            | "drag"
            | "scroll"
            | "type_text"
            | "type_element"
            | "paste"
            | "press_key"
            | "hotkey"
            | "clipboard_set"
            | "wait"
    )
}

/// Extracts unique, valid `{{param_name}}` placeholders in order of first appearance.
/// Safely resynchronizes on nested or stray `{{` (e.g. `{{{{foo}}}}` or `literal {{ then {{foo}}`).
pub fn extract_template_placeholders(template: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut rest = template;
    while let Some(open_idx) = rest.find("{{") {
        let after_open = &rest[open_idx + 2..];
        if after_open.starts_with('{') {
            rest = &rest[open_idx + 1..];
            continue;
        }
        let Some(close_idx) = after_open.find("}}") else {
            break;
        };
        let inner = &after_open[..close_idx];
        if let Some(nested_open) = inner.find("{{") {
            rest = &after_open[nested_open..];
            continue;
        }
        let raw_token = inner.trim();
        if is_valid_param_name(raw_token) && seen.insert(raw_token.to_string()) {
            out.push(raw_token.to_string());
        }
        rest = &after_open[close_idx + 2..];
    }
    out
}

/// Extracts all unique `{{param}}` placeholder names referenced across an `ActionSequence` step list.
pub fn extract_sequence_placeholders(steps: &[ActionSequenceStepInput]) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut collect_str = |s: &str| {
        for name in extract_template_placeholders(s) {
            if seen.insert(name.clone()) {
                out.push(name);
            }
        }
    };
    fn walk_value(val: &Value, depth: usize, collect: &mut impl FnMut(&str)) {
        if depth > MAX_JSON_INTERPOLATION_DEPTH {
            return;
        }
        match val {
            Value::String(s) => collect(s),
            Value::Array(arr) => {
                for v in arr {
                    walk_value(v, depth + 1, collect);
                }
            }
            Value::Object(map) => {
                for v in map.values() {
                    walk_value(v, depth + 1, collect);
                }
            }
            _ => {}
        }
    }
    for step in steps {
        if let Some(ref map) = step.args {
            for v in map.values() {
                walk_value(v, 0, &mut collect_str);
            }
        }
        if let Some(ref map) = step.arguments {
            for v in map.values() {
                walk_value(v, 0, &mut collect_str);
            }
        }
        for v in step.extra.values() {
            walk_value(v, 0, &mut collect_str);
        }
    }
    out
}

fn push_bounded(out: &mut String, s: &str, remaining_budget: &mut usize) -> Result<(), String> {
    if s.len() > *remaining_budget {
        return Err("Rendered playbook output exceeds maximum allowed size.".into());
    }
    *remaining_budget -= s.len();
    out.push_str(s);
    Ok(())
}

/// Single-pass `{{param}}` substitution with a strict output byte budget to prevent
/// template-amplification memory spikes. Substituted values are written verbatim and NEVER
/// re-scanned for `{{...}}` placeholders, eliminating recursive expansion / template injection.
/// Resynchronizes on stray or nested `{{` so `{{{{foo}}}}` expands the inner `{{foo}}` cleanly.
pub fn interpolate_template_bounded(
    template: &str,
    values: &HashMap<String, String>,
    remaining_budget: &mut usize,
) -> Result<String, String> {
    let mut out = String::with_capacity(template.len().min(*remaining_budget));
    let mut rest = template;
    while let Some(open_idx) = rest.find("{{") {
        push_bounded(&mut out, &rest[..open_idx], remaining_budget)?;
        let after_open = &rest[open_idx + 2..];
        if after_open.starts_with('{') {
            push_bounded(&mut out, "{", remaining_budget)?;
            rest = &rest[open_idx + 1..];
            continue;
        }
        let Some(close_idx) = after_open.find("}}") else {
            push_bounded(&mut out, "{{", remaining_budget)?;
            rest = after_open;
            break;
        };
        let inner = &after_open[..close_idx];
        if let Some(nested_open) = inner.find("{{") {
            push_bounded(&mut out, "{{", remaining_budget)?;
            push_bounded(&mut out, &inner[..nested_open], remaining_budget)?;
            rest = &after_open[nested_open..];
            continue;
        }
        let raw_token = inner.trim();
        if is_valid_param_name(raw_token)
            && let Some(replacement) = values.get(raw_token)
        {
            push_bounded(&mut out, replacement, remaining_budget)?;
        } else {
            // Leave unrecognized or undeclared `{{...}}` literally intact.
            push_bounded(&mut out, "{{", remaining_budget)?;
            push_bounded(&mut out, inner, remaining_budget)?;
            push_bounded(&mut out, "}}", remaining_budget)?;
        }
        rest = &after_open[close_idx + 2..];
    }
    push_bounded(&mut out, rest, remaining_budget)?;
    Ok(out)
}

/// Convenience unbounded single-pass `{{param}}` interpolation wrapper.
pub fn interpolate_template(template: &str, values: &HashMap<String, String>) -> String {
    let mut budget = usize::MAX;
    interpolate_template_bounded(template, values, &mut budget).unwrap_or_default()
}

fn check_json_depth(val: &Value, depth: usize) -> Result<(), String> {
    if depth > MAX_JSON_INTERPOLATION_DEPTH {
        return Err("Action sequence step arguments exceed maximum JSON nesting depth.".into());
    }
    match val {
        Value::Array(arr) => {
            for item in arr {
                check_json_depth(item, depth + 1)?;
            }
        }
        Value::Object(map) => {
            for v in map.values() {
                check_json_depth(v, depth + 1)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn interpolate_json_value(
    val: &Value,
    values: &HashMap<String, String>,
    depth: usize,
    remaining_budget: &mut usize,
) -> Result<Value, String> {
    if depth > MAX_JSON_INTERPOLATION_DEPTH {
        return Err("Action sequence step arguments exceed maximum JSON nesting depth.".into());
    }
    match val {
        Value::String(s) => Ok(Value::String(interpolate_template_bounded(
            s,
            values,
            remaining_budget,
        )?)),
        Value::Array(arr) => {
            let mut next = Vec::new();
            for item in arr {
                next.push(interpolate_json_value(
                    item,
                    values,
                    depth + 1,
                    remaining_budget,
                )?);
            }
            Ok(Value::Array(next))
        }
        Value::Object(map) => {
            let mut next = serde_json::Map::new();
            for (k, v) in map {
                next.insert(
                    k.clone(),
                    interpolate_json_value(v, values, depth + 1, remaining_budget)?,
                );
            }
            Ok(Value::Object(next))
        }
        other => Ok(other.clone()),
    }
}

/// Normalizes a persisted playbook on load (strips any accidentally saved default values on
/// `secret: true` parameters so secrets are never retained on disk).
pub fn sanitize_playbook_for_storage(pb: &mut Playbook) {
    for param in &mut pb.params {
        if param.secret {
            param.default_value = None;
        }
    }
    pb.builtin = false;
}

/// Validates and normalizes a playbook loaded from disk against the same structural, size, step,
/// nesting-depth, and secret-hygiene bounds enforced at save time.
pub fn sanitize_and_validate_loaded_playbook(mut pb: Playbook) -> Result<Playbook, String> {
    sanitize_playbook_for_storage(&mut pb);
    let id = pb.id;
    let created_at = pb.created_at;
    let updated_at = pb.updated_at;
    let input = UpsertPlaybookInput {
        id: Some(id.clone()),
        name: pb.name,
        description: pb.description,
        host_id: pb.host_id,
        tags: pb.tags,
        params: pb.params,
        kind: pb.kind,
    };
    validate_and_normalize_playbook(input, id, created_at, updated_at)
}

/// Validates and normalizes an incoming playbook create/update payload.
pub fn validate_and_normalize_playbook(
    input: UpsertPlaybookInput,
    resolved_id: String,
    created_at: String,
    updated_at: String,
) -> Result<Playbook, String> {
    if !is_valid_playbook_id(&resolved_id) || is_builtin_playbook_id(&resolved_id) {
        return Err(
            "Invalid playbook id: must be 1-64 ASCII alphanumeric, '-' or '_' characters and not start with 'builtin-'."
                .into(),
        );
    }

    let name = input.name.trim().to_string();
    if name.is_empty() {
        return Err("Playbook name is required.".into());
    }
    if name.chars().count() > MAX_PLAYBOOK_NAME_CHARS {
        return Err(format!(
            "Playbook name exceeds maximum length of {MAX_PLAYBOOK_NAME_CHARS} characters."
        ));
    }

    let description = input
        .description
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    if let Some(ref desc) = description
        && desc.chars().count() > MAX_PLAYBOOK_DESC_CHARS
    {
        return Err(format!(
            "Playbook description exceeds maximum length of {MAX_PLAYBOOK_DESC_CHARS} characters."
        ));
    }

    let host_id = match input.host_id {
        Some(raw) => {
            let trimmed = raw.trim().to_string();
            if trimmed.is_empty() {
                None
            } else if !is_valid_host_id(&trimmed) {
                return Err(format!("Invalid hostId \"{trimmed}\"."));
            } else {
                Some(trimmed)
            }
        }
        None => None,
    };

    let mut tags = Vec::new();
    let mut seen_tags = HashSet::new();
    for raw_tag in input.tags {
        let t = raw_tag.trim().to_string();
        if t.is_empty() || t.chars().count() > 32 {
            continue;
        }
        if seen_tags.insert(t.to_ascii_lowercase()) {
            tags.push(t);
            if tags.len() >= MAX_PLAYBOOK_TAGS {
                break;
            }
        }
    }

    if input.params.len() > MAX_PLAYBOOK_PARAMS {
        return Err(format!(
            "Playbook supports at most {MAX_PLAYBOOK_PARAMS} parameters."
        ));
    }
    let mut params = Vec::new();
    let mut seen_params = HashSet::new();
    for p in input.params {
        let pname = p.name.trim().to_string();
        if !is_valid_param_name(&pname) {
            return Err(format!(
                "Invalid parameter name \"{pname}\": use 1-48 ASCII letters, digits, '-' or '_' (starting with a letter or '_')."
            ));
        }
        if !seen_params.insert(pname.clone()) {
            return Err(format!("Duplicate playbook parameter \"{pname}\"."));
        }
        let label = p
            .label
            .map(|s| s.trim().chars().take(64).collect::<String>())
            .filter(|s| !s.is_empty());
        let pdesc = p
            .description
            .map(|s| s.trim().chars().take(200).collect::<String>())
            .filter(|s| !s.is_empty());
        // Never persist a default value for secret parameters!
        let default_value = if p.secret {
            None
        } else {
            match p.default_value {
                Some(v) if v.len() > MAX_PLAYBOOK_PARAM_VALUE_BYTES => {
                    return Err(format!(
                        "Default value for parameter \"{pname}\" exceeds maximum size of {MAX_PLAYBOOK_PARAM_VALUE_BYTES} bytes."
                    ));
                }
                Some(v) if v.is_empty() => None,
                other => other,
            }
        };
        params.push(PlaybookParam {
            name: pname,
            label,
            description: pdesc,
            default_value,
            required: p.required,
            secret: p.secret,
        });
    }

    let kind = match input.kind {
        PlaybookKind::Prompt {
            prompt,
            autonomy_mode,
            max_steps,
        } => {
            let trimmed = prompt.trim().to_string();
            if trimmed.is_empty() {
                return Err("Prompt playbook requires a non-empty prompt template.".into());
            }
            if trimmed.len() > MAX_PLAYBOOK_PROMPT_BYTES {
                return Err(format!(
                    "Prompt template exceeds maximum size of {MAX_PLAYBOOK_PROMPT_BYTES} bytes."
                ));
            }
            PlaybookKind::Prompt {
                prompt: trimmed,
                autonomy_mode,
                max_steps: max_steps.map(|n| n.clamp(1, MAX_PLAYBOOK_AGENT_STEPS)),
            }
        }
        PlaybookKind::ActionSequence {
            steps,
            pause_before_submit,
            settle_ms,
        } => {
            if steps.is_empty() {
                return Err("Action sequence playbook requires at least 1 step.".into());
            }
            if steps.len() > MAX_PLAYBOOK_STEPS {
                return Err(format!(
                    "Action sequence playbook supports at most {MAX_PLAYBOOK_STEPS} steps."
                ));
            }
            let serialized_len = serde_json::to_vec(&steps)
                .map_err(|e| format!("Failed validating action sequence payload: {e}"))?
                .len();
            if serialized_len > MAX_PLAYBOOK_SEQUENCE_BYTES {
                return Err(format!(
                    "Action sequence playbook payload exceeds maximum size of {MAX_PLAYBOOK_SEQUENCE_BYTES} bytes."
                ));
            }
            for (ix, step) in steps.iter().enumerate() {
                let raw_act = if step.action.trim().is_empty() {
                    step.tool.as_deref().unwrap_or("")
                } else {
                    step.action.as_str()
                };
                if raw_act.trim().is_empty() {
                    return Err(format!("Step {} is missing an \"action\" field.", ix + 1));
                }
                if !is_allowed_sequence_action(raw_act) {
                    return Err(format!(
                        "Step {} has unsupported action \"{raw_act}\".",
                        ix + 1
                    ));
                }
                if let Some(ref map) = step.args {
                    for v in map.values() {
                        check_json_depth(v, 0)?;
                    }
                }
                if let Some(ref map) = step.arguments {
                    for v in map.values() {
                        check_json_depth(v, 0)?;
                    }
                }
                for v in step.extra.values() {
                    check_json_depth(v, 0)?;
                }
            }
            PlaybookKind::ActionSequence {
                steps,
                pause_before_submit,
                settle_ms: settle_ms.map(|ms| ms.min(5_000)),
            }
        }
    };

    Ok(Playbook {
        id: resolved_id,
        name,
        description,
        host_id,
        tags,
        params,
        kind,
        builtin: false,
        created_at,
        updated_at,
    })
}

#[derive(Debug, Clone)]
pub struct ResolvedPlaybookParams {
    pub values: HashMap<String, String>,
    pub masked: HashMap<String, String>,
}

/// Resolves and validates supplied parameter values against `playbook.params`.
pub fn resolve_playbook_params(
    playbook: &Playbook,
    supplied: &HashMap<String, String>,
) -> Result<ResolvedPlaybookParams, String> {
    let mut resolved = HashMap::new();
    let mut masked = HashMap::new();
    let mut missing = Vec::new();

    for param in &playbook.params {
        let supplied_val = supplied.get(&param.name).map(|s| s.as_str());
        let chosen = match supplied_val {
            Some(v) if !v.is_empty() => {
                if v.len() > MAX_PLAYBOOK_PARAM_VALUE_BYTES {
                    return Err(format!(
                        "Parameter \"{}\" exceeds maximum value size of {MAX_PLAYBOOK_PARAM_VALUE_BYTES} bytes.",
                        param.name
                    ));
                }
                Some(v.to_string())
            }
            _ => {
                if param.secret {
                    None
                } else {
                    param.default_value.clone().filter(|d| !d.is_empty())
                }
            }
        };

        match chosen {
            Some(val) => {
                let mask_val = if param.secret {
                    "••••".to_string()
                } else {
                    val.clone()
                };
                resolved.insert(param.name.clone(), val);
                masked.insert(param.name.clone(), mask_val);
            }
            None if param.required => {
                missing.push(param.name.clone());
            }
            None => {
                resolved.insert(param.name.clone(), String::new());
                masked.insert(param.name.clone(), String::new());
            }
        }
    }

    if !missing.is_empty() {
        return Err(format!(
            "Missing required parameter(s) for playbook \"{}\": {}",
            playbook.name,
            missing.join(", ")
        ));
    }

    Ok(ResolvedPlaybookParams {
        values: resolved,
        masked,
    })
}

/// Renders a playbook for direct execution (AI prompt or deterministic action sequence).
pub fn render_playbook_for_execution(
    playbook: &Playbook,
    supplied: &HashMap<String, String>,
) -> Result<RenderedPlaybook, String> {
    let ResolvedPlaybookParams {
        values,
        masked: masked_values,
    } = resolve_playbook_params(playbook, supplied)?;
    match &playbook.kind {
        PlaybookKind::Prompt {
            prompt,
            autonomy_mode,
            max_steps,
        } => {
            let mut prompt_budget = MAX_RENDERED_PROMPT_BYTES;
            let rendered_prompt =
                interpolate_template_bounded(prompt, &values, &mut prompt_budget)?;
            let mut summary_budget = MAX_RENDERED_PROMPT_BYTES;
            let safe_summary =
                interpolate_template_bounded(prompt, &masked_values, &mut summary_budget)?;
            Ok(RenderedPlaybook::Prompt {
                prompt: rendered_prompt,
                autonomy_mode: *autonomy_mode,
                max_steps: *max_steps,
                display_summary: safe_summary,
            })
        }
        PlaybookKind::ActionSequence {
            steps,
            pause_before_submit,
            settle_ms,
        } => {
            let mut seq_budget = MAX_RENDERED_SEQUENCE_BYTES;
            let mut rendered_steps = Vec::new();
            for step in steps {
                let args = match &step.args {
                    Some(map) => {
                        let mut m = HashMap::new();
                        for (k, v) in map {
                            m.insert(
                                k.clone(),
                                interpolate_json_value(v, &values, 0, &mut seq_budget)?,
                            );
                        }
                        Some(m)
                    }
                    None => None,
                };
                let arguments = match &step.arguments {
                    Some(map) => {
                        let mut m = HashMap::new();
                        for (k, v) in map {
                            m.insert(
                                k.clone(),
                                interpolate_json_value(v, &values, 0, &mut seq_budget)?,
                            );
                        }
                        Some(m)
                    }
                    None => None,
                };
                let mut extra = HashMap::new();
                for (k, v) in &step.extra {
                    extra.insert(
                        k.clone(),
                        interpolate_json_value(v, &values, 0, &mut seq_budget)?,
                    );
                }
                rendered_steps.push(ActionSequenceStepInput {
                    action: step.action.clone(),
                    tool: step.tool.clone(),
                    args,
                    arguments,
                    delay_after_ms: step.delay_after_ms,
                    extra,
                });
            }
            let redact_text_telemetry = playbook.params.iter().any(|p| {
                p.secret && values.get(&p.name).is_some_and(|v| !v.is_empty())
            });
            Ok(RenderedPlaybook::ActionSequence {
                steps: rendered_steps,
                pause_before_submit: *pause_before_submit,
                settle_ms: *settle_ms,
                redact_text_telemetry,
            })
        }
    }
}

/// Renders a playbook into an MCP `prompts/get` message text payload.
/// Sequences with `<= 8` steps render as a single `desktop_action_sequence` payload; longer
/// recorded playbooks (9–24 steps) are automatically split into ordered `<= 8`-step batches.
pub fn render_playbook_as_mcp_prompt(
    playbook: &Playbook,
    supplied: &HashMap<String, String>,
) -> Result<String, String> {
    match render_playbook_for_execution(playbook, supplied)? {
        RenderedPlaybook::Prompt { prompt, .. } => Ok(prompt),
        RenderedPlaybook::ActionSequence {
            steps,
            pause_before_submit,
            settle_ms,
            ..
        } => {
            let settle = settle_ms.unwrap_or(200);
            if steps.len() <= MAX_SINGLE_TURN_SEQUENCE_STEPS {
                let payload = json!({
                    "steps": steps,
                    "pauseBeforeSubmit": pause_before_submit,
                    "settleMs": settle,
                });
                let pretty = serde_json::to_string_pretty(&payload)
                    .unwrap_or_else(|_| payload.to_string());
                Ok(format!(
                    "Execute the VersyxDesk playbook \"{}\" using the `desktop_action_sequence` MCP tool with the following arguments:\n\n```json\n{pretty}\n```",
                    playbook.name
                ))
            } else {
                let chunks: Vec<&[ActionSequenceStepInput]> =
                    steps.chunks(MAX_SINGLE_TURN_SEQUENCE_STEPS).collect();
                let total_batches = chunks.len();
                let mut sections = vec![format!(
                    "Execute the {}-step VersyxDesk playbook \"{}\" by invoking `desktop_action_sequence` for each ordered batch below (1/{total_batches} through {total_batches}/{total_batches}):",
                    steps.len(),
                    playbook.name
                )];
                for (ix, chunk) in chunks.into_iter().enumerate() {
                    let payload = json!({
                        "steps": chunk,
                        "pauseBeforeSubmit": pause_before_submit,
                        "settleMs": settle,
                    });
                    let pretty = serde_json::to_string_pretty(&payload)
                        .unwrap_or_else(|_| payload.to_string());
                    sections.push(format!(
                        "### Batch {}/{total_batches}\n```json\n{pretty}\n```",
                        ix + 1
                    ));
                }
                Ok(sections.join("\n\n"))
            }
        }
    }
}

/// Localized UI display metadata for a Playbook without mutating persisted IDs, prompts,
/// parameter variable names, or user-authored custom Playbooks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalizedPlaybookParamDisplay {
    pub label: Option<String>,
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalizedPlaybookDisplay {
    pub name: String,
    pub description: Option<String>,
    pub params: Vec<LocalizedPlaybookParamDisplay>,
}

/// Returns localized display strings (`name`, `description`, and parameter labels/descriptions)
/// for built-in starter playbooks while preserving user-authored playbooks verbatim and never
/// mutating persisted `builtin-*` IDs, parameter names, default values, or execution prompts.
pub fn localize_builtin_playbook_display(
    playbook: &Playbook,
    lang: crate::i18n::ResolvedLanguage,
) -> LocalizedPlaybookDisplay {
    use crate::i18n::{self, MsgKey};

    if !playbook.builtin {
        return LocalizedPlaybookDisplay {
            name: playbook.name.clone(),
            description: playbook.description.clone(),
            params: playbook
                .params
                .iter()
                .map(|p| LocalizedPlaybookParamDisplay {
                    label: p.label.clone(),
                    description: p.description.clone(),
                })
                .collect(),
        };
    }

    let (name_key, desc_key) = match playbook.id.as_str() {
        "builtin-notepad-note" => (
            Some(MsgKey::CorePlaybookNotepadName),
            Some(MsgKey::CorePlaybookNotepadDesc),
        ),
        "builtin-sysinfo-powershell" => (
            Some(MsgKey::CorePlaybookSysinfoName),
            Some(MsgKey::CorePlaybookSysinfoDesc),
        ),
        "builtin-launch-app" => (
            Some(MsgKey::CorePlaybookLaunchAppName),
            Some(MsgKey::CorePlaybookLaunchAppDesc),
        ),
        "builtin-inspect-desktop" => (
            Some(MsgKey::CorePlaybookInspectName),
            Some(MsgKey::CorePlaybookInspectDesc),
        ),
        "builtin-open-run-dialog" => (
            Some(MsgKey::CorePlaybookRunDialogName),
            Some(MsgKey::CorePlaybookRunDialogDesc),
        ),
        _ => (None, None),
    };

    let params = playbook
        .params
        .iter()
        .map(|p| {
            let (lbl_key, pdesc_key) = match (playbook.id.as_str(), p.name.as_str()) {
                ("builtin-notepad-note", "note_text") => (
                    Some(MsgKey::CorePlaybookNotepadParamLabel),
                    Some(MsgKey::CorePlaybookNotepadParamDesc),
                ),
                ("builtin-launch-app", "app_name") => (
                    Some(MsgKey::CorePlaybookLaunchAppParamLabel),
                    Some(MsgKey::CorePlaybookLaunchAppParamDesc),
                ),
                ("builtin-open-run-dialog", "command") => (
                    Some(MsgKey::CorePlaybookRunDialogParamLabel),
                    Some(MsgKey::CorePlaybookRunDialogParamDesc),
                ),
                _ => (None, None),
            };
            LocalizedPlaybookParamDisplay {
                label: lbl_key
                    .map(|k| i18n::t(lang, k).into_owned())
                    .or_else(|| p.label.clone()),
                description: pdesc_key
                    .map(|k| i18n::t(lang, k).into_owned())
                    .or_else(|| p.description.clone()),
            }
        })
        .collect();

    LocalizedPlaybookDisplay {
        name: name_key
            .map(|k| i18n::t(lang, k).into_owned())
            .unwrap_or_else(|| playbook.name.clone()),
        description: desc_key
            .map(|k| i18n::t(lang, k).into_owned())
            .or_else(|| playbook.description.clone()),
        params,
    }
}

/// Built-in starter playbooks merged dynamically alongside user playbooks (read-only).
pub fn builtin_playbooks() -> Vec<Playbook> {
    let mut win_r_args = HashMap::new();
    win_r_args.insert("keys".to_string(), json!(["Win", "r"]));

    let mut type_cmd_args = HashMap::new();
    type_cmd_args.insert("text".to_string(), json!("{{command}}"));
    type_cmd_args.insert("submit".to_string(), json!(true));

    vec![
        Playbook {
            id: "builtin-notepad-note".into(),
            name: "Open Notepad & write note".into(),
            description: Some("Launch Notepad via Win+R, write a note, and confirm it renders cleanly.".into()),
            host_id: None,
            tags: vec!["starter".into(), "windows".into()],
            params: vec![PlaybookParam {
                name: "note_text".into(),
                label: Some("Note text".into()),
                description: Some("Message to type inside Notepad".into()),
                default_value: Some("VersyxDesk quick status check".into()),
                required: false,
                secret: false,
            }],
            kind: PlaybookKind::Prompt {
                prompt: "Open Notepad via Win+R, type the following note along with today's date: \"{{note_text}}\", and verify it appears cleanly.".into(),
                autonomy_mode: None,
                max_steps: Some(12),
            },
            builtin: true,
            created_at: String::new(),
            updated_at: String::new(),
        },
        Playbook {
            id: "builtin-sysinfo-powershell".into(),
            name: "Check system info in PowerShell".into(),
            description: Some("Inspect Windows version, hardware, and environment details via PowerShell.".into()),
            host_id: None,
            tags: vec!["starter".into(), "diagnostics".into()],
            params: vec![],
            kind: PlaybookKind::Prompt {
                prompt: "Open PowerShell, inspect the current environment and system info, and summarise what you see.".into(),
                autonomy_mode: None,
                max_steps: Some(14),
            },
            builtin: true,
            created_at: String::new(),
            updated_at: String::new(),
        },
        Playbook {
            id: "builtin-launch-app".into(),
            name: "Launch & inspect Windows app".into(),
            description: Some("Open any Windows app by executable or name and report its state.".into()),
            host_id: None,
            tags: vec!["starter".into(), "parameterized".into()],
            params: vec![PlaybookParam {
                name: "app_name".into(),
                label: Some("Application".into()),
                description: Some("Executable or app name (e.g. calc.exe, taskmgr, notepad)".into()),
                default_value: Some("calc.exe".into()),
                required: true,
                secret: false,
            }],
            kind: PlaybookKind::Prompt {
                prompt: "Launch {{app_name}} on this Windows desktop, wait for its window to become visible, and summarize what is displayed.".into(),
                autonomy_mode: None,
                max_steps: Some(12),
            },
            builtin: true,
            created_at: String::new(),
            updated_at: String::new(),
        },
        Playbook {
            id: "builtin-inspect-desktop".into(),
            name: "Inspect current desktop state".into(),
            description: Some("Capture the desktop and list all visible windows and taskbar items.".into()),
            host_id: None,
            tags: vec!["starter".into(), "read-only".into()],
            params: vec![],
            kind: PlaybookKind::Prompt {
                prompt: "Take a screenshot of the current Windows desktop and describe every open window and taskbar item.".into(),
                autonomy_mode: Some(AutonomyMode::Ask),
                max_steps: Some(4),
            },
            builtin: true,
            created_at: String::new(),
            updated_at: String::new(),
        },
        Playbook {
            id: "builtin-open-run-dialog".into(),
            name: "Run dialog quick launch".into(),
            description: Some("Deterministic action sequence: Win+R then type a command (pauses before Enter).".into()),
            host_id: None,
            tags: vec!["starter".into(), "sequence".into()],
            params: vec![PlaybookParam {
                name: "command".into(),
                label: Some("Command".into()),
                description: Some("Command to type into the Windows Run dialog".into()),
                default_value: Some("notepad".into()),
                required: true,
                secret: false,
            }],
            kind: PlaybookKind::ActionSequence {
                steps: vec![
                    ActionSequenceStepInput {
                        action: "hotkey".into(),
                        tool: None,
                        args: Some(win_r_args),
                        arguments: None,
                        delay_after_ms: Some(350),
                        extra: HashMap::new(),
                    },
                    ActionSequenceStepInput {
                        action: "type_text".into(),
                        tool: None,
                        args: Some(type_cmd_args),
                        arguments: None,
                        delay_after_ms: None,
                        extra: HashMap::new(),
                    },
                ],
                pause_before_submit: true,
                settle_ms: Some(250),
            },
            builtin: true,
            created_at: String::new(),
            updated_at: String::new(),
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_pass_interpolation_blocks_recursive_placeholder_injection() {
        let mut values = HashMap::new();
        values.insert("first".into(), "{{second}}".into());
        values.insert("second".into(), "INJECTED".into());

        // Single-pass: `{{first}}` expands to literal `{{second}}`, NEVER re-expanded to `INJECTED`!
        let out = interpolate_template("Run {{first}} then {{ second }} and {{unknown}}", &values);
        assert_eq!(out, "Run {{second}} then INJECTED and {{unknown}}");
    }

    #[test]
    fn extract_placeholders_deduplicates_and_ignores_invalid_tokens() {
        let found = extract_template_placeholders(
            "Open {{app_name}} with {{ args-1 }}, retry {{app_name}}, ignore {{bad space}} and {{123num}} and {{unclosed",
        );
        assert_eq!(found, vec!["app_name".to_string(), "args-1".to_string()]);
    }

    #[test]
    fn validation_strips_secret_defaults_and_rejects_builtin_ids() {
        let input = UpsertPlaybookInput {
            id: None,
            name: "Deploy helper".into(),
            description: Some("Runs deploy".into()),
            host_id: None,
            tags: vec!["deploy".into(), "DEPLOY".into()],
            params: vec![PlaybookParam {
                name: "api_token".into(),
                label: Some("Token".into()),
                description: None,
                default_value: Some("super-secret-should-be-stripped".into()),
                required: true,
                secret: true,
            }],
            kind: PlaybookKind::Prompt {
                prompt: "Use {{api_token}}".into(),
                autonomy_mode: Some(AutonomyMode::Confirm),
                max_steps: Some(999),
            },
        };

        // Reserved builtin prefix rejected
        assert!(
            validate_and_normalize_playbook(
                input.clone(),
                "builtin-fake".into(),
                "2026-01-01T00:00:00Z".into(),
                "2026-01-01T00:00:00Z".into()
            )
            .is_err()
        );

        let pb = validate_and_normalize_playbook(
            input,
            "pb-deploy".into(),
            "2026-01-01T00:00:00Z".into(),
            "2026-01-01T00:00:00Z".into(),
        )
        .expect("valid playbook");
        assert_eq!(pb.tags, vec!["deploy"]);
        assert_eq!(pb.params[0].default_value, None, "secret default must be stripped");
        match pb.kind {
            PlaybookKind::Prompt { max_steps, .. } => {
                assert_eq!(max_steps, Some(MAX_PLAYBOOK_AGENT_STEPS))
            }
            _ => panic!("expected prompt"),
        }

        // Missing required secret param returns error
        assert!(render_playbook_for_execution(&pb, &HashMap::new()).is_err());

        // Supplied secret param expands into prompt while remaining masked in display_summary
        let mut supplied = HashMap::new();
        supplied.insert("api_token".into(), "tok-12345".into());
        match render_playbook_for_execution(&pb, &supplied).expect("renders") {
            RenderedPlaybook::Prompt {
                prompt,
                display_summary,
                ..
            } => {
                assert_eq!(prompt, "Use tok-12345");
                assert_eq!(display_summary, "Use ••••");
            }
            _ => panic!("expected prompt"),
        }
    }

    #[test]
    fn action_sequence_playbook_interpolates_nested_args_and_renders_mcp_prompt() {
        let run_pb = builtin_playbooks()
            .into_iter()
            .find(|p| p.id == "builtin-open-run-dialog")
            .expect("builtin sequence");
        let mut supplied = HashMap::new();
        supplied.insert("command".into(), "wt.exe".into());

        match render_playbook_for_execution(&run_pb, &supplied).expect("renders sequence") {
            RenderedPlaybook::ActionSequence {
                steps,
                pause_before_submit,
                ..
            } => {
                assert!(pause_before_submit);
                assert_eq!(steps.len(), 2);
                let text_val = steps[1]
                    .args
                    .as_ref()
                    .and_then(|m| m.get("text"))
                    .and_then(|v| v.as_str());
                assert_eq!(text_val, Some("wt.exe"));
            }
            _ => panic!("expected ActionSequence"),
        }

        let mcp_text = render_playbook_as_mcp_prompt(&run_pb, &supplied).expect("mcp render");
        assert!(mcp_text.contains("desktop_action_sequence"));
        assert!(mcp_text.contains("\"wt.exe\""));
    }

    #[test]
    fn nested_and_stray_braces_resync_without_skipping_valid_params() {
        let mut values = HashMap::new();
        values.insert("foo".into(), "BAR".into());
        values.insert("app_name".into(), "calc.exe".into());

        assert_eq!(
            extract_template_placeholders("{{{{foo}}}}"),
            vec!["foo".to_string()]
        );
        assert_eq!(interpolate_template("{{{{foo}}}}", &values), "{{BAR}}");

        assert_eq!(
            extract_template_placeholders("{{{foo}}}"),
            vec!["foo".to_string()]
        );
        assert_eq!(interpolate_template("{{{foo}}}", &values), "{BAR}");

        assert_eq!(
            extract_template_placeholders("{{{{{foo}}}}}"),
            vec!["foo".to_string()]
        );
        assert_eq!(
            interpolate_template("{{{{{foo}}}}}", &values),
            "{{{BAR}}}"
        );
        assert_eq!(interpolate_template("{{{unknown}}}", &values), "{{{unknown}}}");
        assert_eq!(interpolate_template("{{{", &values), "{{{");

        let stray = "Literal {{ prefix then open {{app_name}} and {{foo}}";
        assert_eq!(
            extract_template_placeholders(stray),
            vec!["app_name".to_string(), "foo".to_string()]
        );
        assert_eq!(
            interpolate_template(stray, &values),
            "Literal {{ prefix then open calc.exe and BAR"
        );
    }

    #[test]
    fn validation_enforces_sequence_size_depth_and_utf8_default_byte_cap() {
        // 1. Oversized multi-byte UTF-8 default value (> 4096 bytes) rejected cleanly
        let utf8_default: String = "🚀".repeat(1500); // 6000 bytes, only 1500 chars
        let bad_default = UpsertPlaybookInput {
            id: None,
            name: "UTF8 Default".into(),
            description: None,
            host_id: None,
            tags: vec![],
            params: vec![PlaybookParam {
                name: "msg".into(),
                label: None,
                description: None,
                default_value: Some(utf8_default),
                required: false,
                secret: false,
            }],
            kind: PlaybookKind::Prompt {
                prompt: "{{msg}}".into(),
                autonomy_mode: None,
                max_steps: None,
            },
        };
        assert!(
            validate_and_normalize_playbook(
                bad_default,
                "pb-utf8".into(),
                String::new(),
                String::new()
            )
            .is_err()
        );

        // 2. Deeply nested ActionSequence JSON (> MAX_JSON_INTERPOLATION_DEPTH) rejected at save
        let mut deep = json!("leaf");
        for _ in 0..=MAX_JSON_INTERPOLATION_DEPTH + 1 {
            deep = json!({ "nested": deep });
        }
        let mut args = HashMap::new();
        args.insert("text".into(), deep);
        let deep_seq = UpsertPlaybookInput {
            id: None,
            name: "Deep Seq".into(),
            description: None,
            host_id: None,
            tags: vec![],
            params: vec![],
            kind: PlaybookKind::ActionSequence {
                steps: vec![ActionSequenceStepInput {
                    action: "type_text".into(),
                    tool: None,
                    args: Some(args),
                    arguments: None,
                    delay_after_ms: None,
                    extra: HashMap::new(),
                }],
                pause_before_submit: true,
                settle_ms: None,
            },
        };
        assert!(
            validate_and_normalize_playbook(
                deep_seq,
                "pb-deep".into(),
                String::new(),
                String::new()
            )
            .is_err()
        );

        // 3. Oversized ActionSequence (> 64 KiB) rejected at save
        let mut huge_args = HashMap::new();
        huge_args.insert("text".into(), json!("X".repeat(MAX_PLAYBOOK_SEQUENCE_BYTES + 1024)));
        let huge_seq = UpsertPlaybookInput {
            id: None,
            name: "Huge Seq".into(),
            description: None,
            host_id: None,
            tags: vec![],
            params: vec![],
            kind: PlaybookKind::ActionSequence {
                steps: vec![ActionSequenceStepInput {
                    action: "type_text".into(),
                    tool: None,
                    args: Some(huge_args),
                    arguments: None,
                    delay_after_ms: None,
                    extra: HashMap::new(),
                }],
                pause_before_submit: true,
                settle_ms: None,
            },
        };
        assert!(
            validate_and_normalize_playbook(
                huge_seq,
                "pb-huge".into(),
                String::new(),
                String::new()
            )
            .is_err()
        );
    }

    #[test]
    fn template_expansion_enforces_rendered_output_caps() {
        let param_val = "A".repeat(MAX_PLAYBOOK_PARAM_VALUE_BYTES);
        let mut supplied = HashMap::new();
        supplied.insert("x".into(), param_val);

        // 1. Prompt amplification (`{{x}}` repeated 20 times * 4 KiB = 80 KiB > 64 KiB cap) rejected
        let prompt_pb = validate_and_normalize_playbook(
            UpsertPlaybookInput {
                id: None,
                name: "Amplified Prompt".into(),
                description: None,
                host_id: None,
                tags: vec![],
                params: vec![PlaybookParam {
                    name: "x".into(),
                    label: None,
                    description: None,
                    default_value: None,
                    required: true,
                    secret: false,
                }],
                kind: PlaybookKind::Prompt {
                    prompt: "{{x}}".repeat(20),
                    autonomy_mode: None,
                    max_steps: None,
                },
            },
            "pb-amp-prompt".into(),
            String::new(),
            String::new(),
        )
        .expect("template itself fits within 16 KiB save cap");
        let err = render_playbook_for_execution(&prompt_pb, &supplied)
            .expect_err("expanded 80 KiB prompt must exceed 64 KiB cap");
        assert!(err.contains("exceeds maximum allowed size"));
        assert!(render_playbook_as_mcp_prompt(&prompt_pb, &supplied).is_err());

        // 2. ActionSequence amplification across multiple steps (> 128 KiB cumulative cap) rejected
        let mut step_args = HashMap::new();
        step_args.insert("text".into(), json!("{{x}}".repeat(12))); // 48 KiB per step
        let seq_pb = validate_and_normalize_playbook(
            UpsertPlaybookInput {
                id: None,
                name: "Amplified Seq".into(),
                description: None,
                host_id: None,
                tags: vec![],
                params: vec![PlaybookParam {
                    name: "x".into(),
                    label: None,
                    description: None,
                    default_value: None,
                    required: true,
                    secret: false,
                }],
                kind: PlaybookKind::ActionSequence {
                    steps: (0..3)
                        .map(|_| ActionSequenceStepInput {
                            action: "type_text".into(),
                            tool: None,
                            args: Some(step_args.clone()),
                            arguments: None,
                            delay_after_ms: None,
                            extra: HashMap::new(),
                        })
                        .collect(), // 3 * 48 KiB = 144 KiB > 128 KiB cap
                    pause_before_submit: true,
                    settle_ms: None,
                },
            },
            "pb-amp-seq".into(),
            String::new(),
            String::new(),
        )
        .expect("sequence itself fits within 64 KiB save cap");
        let seq_err = render_playbook_for_execution(&seq_pb, &supplied)
            .expect_err("expanded 144 KiB sequence must exceed 128 KiB cap");
        assert!(seq_err.contains("exceeds maximum allowed size"));

        // 3. Within-budget expansion succeeds cleanly
        let mut small = HashMap::new();
        small.insert("x".into(), "ok".into());
        assert!(render_playbook_for_execution(&prompt_pb, &small).is_ok());
        assert!(render_playbook_for_execution(&seq_pb, &small).is_ok());
    }

    #[test]
    fn supports_up_to_24_steps_and_chunks_mcp_prompt_into_8_step_batches() {
        let mk_step = |ms: u64| {
            let mut args = HashMap::new();
            args.insert("ms".into(), json!(ms));
            ActionSequenceStepInput {
                action: "wait".into(),
                tool: None,
                args: Some(args),
                arguments: None,
                delay_after_ms: None,
                extra: HashMap::new(),
            }
        };

        // 24 steps valid; 25 steps rejected
        let pb24 = validate_and_normalize_playbook(
            UpsertPlaybookInput {
                id: None,
                name: "24-Step Recorded Flow".into(),
                description: None,
                host_id: None,
                tags: vec!["recorded".into()],
                params: vec![],
                kind: PlaybookKind::ActionSequence {
                    steps: (0..24).map(|i| mk_step(100 + i)).collect(),
                    pause_before_submit: true,
                    settle_ms: Some(150),
                },
            },
            "pb-24".into(),
            String::new(),
            String::new(),
        )
        .expect("24-step ActionSequence playbook must validate");

        assert!(
            validate_and_normalize_playbook(
                UpsertPlaybookInput {
                    id: None,
                    name: "25-Step Too Long".into(),
                    description: None,
                    host_id: None,
                    tags: vec![],
                    params: vec![],
                    kind: PlaybookKind::ActionSequence {
                        steps: (0..25).map(|_| mk_step(100)).collect(),
                        pause_before_submit: true,
                        settle_ms: None,
                    },
                },
                "pb-25".into(),
                String::new(),
                String::new(),
            )
            .is_err()
        );

        let mcp_text = render_playbook_as_mcp_prompt(&pb24, &HashMap::new()).unwrap();
        assert!(mcp_text.contains("Batch 1/3"));
        assert!(mcp_text.contains("Batch 2/3"));
        assert!(mcp_text.contains("Batch 3/3"));
    }

    #[test]
    fn localize_builtin_playbook_display_preserves_ids_prompts_and_user_playbooks() {
        let builtins = builtin_playbooks();
        assert_eq!(builtins.len(), 5);

        for pb in &builtins {
            let en = localize_builtin_playbook_display(pb, crate::i18n::ResolvedLanguage::ENGLISH);
            assert_eq!(en.name, pb.name);
            assert_eq!(en.description, pb.description);
            assert_eq!(en.params.len(), pb.params.len());
            for (loc_p, orig_p) in en.params.iter().zip(pb.params.iter()) {
                assert_eq!(loc_p.label, orig_p.label);
                assert_eq!(loc_p.description, orig_p.description);
            }

            let pseudo =
                localize_builtin_playbook_display(pb, crate::i18n::ResolvedLanguage::pseudo());
            assert_ne!(pseudo.name, pb.name, "built-in {} name must localize", pb.id);
            assert!(
                pseudo.description.as_deref() != pb.description.as_deref(),
                "built-in {} description must localize",
                pb.id
            );
            // Persisted ID and prompt/param names remain immutable.
            assert!(pb.id.starts_with("builtin-"));
        }

        // User-authored custom playbooks must never be altered or pseudo-localized.
        let mut custom = builtins[0].clone();
        custom.id = "pb-user-1".into();
        custom.name = "My Custom Flow".into();
        custom.description = Some("Keep verbatim".into());
        custom.builtin = false;
        let custom_pseudo =
            localize_builtin_playbook_display(&custom, crate::i18n::ResolvedLanguage::pseudo());
        assert_eq!(custom_pseudo.name, "My Custom Flow");
        assert_eq!(custom_pseudo.description.as_deref(), Some("Keep verbatim"));
    }
}
