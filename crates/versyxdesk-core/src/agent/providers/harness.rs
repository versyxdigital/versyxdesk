use crate::agent::providers::anthropic::DiscoveredModel;
use crate::agent::tools::{
    ProviderTurnResult, StepTurnContext, build_desktop_system_prompt_for_ctx,
    build_json_fallback_suffix_for_ctx, build_turn_user_text, parse_json_action_from_text,
};
use crate::desktop::coop::MAX_AGENTS_PER_SESSION_HARD_CAP;
use crate::desktop::native_proto::validate_dir_chain_no_disallowed_reparse;
use crate::store::config::{CONFIG_STORE, is_path_symlink_or_reparse, restrict_path_to_owner};
use crate::types::{AgentWindowTarget, HarnessPreset, LocalHarnessProviderConfig, ScreenRegion};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::Serialize;
use serde_json::json;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::watch;
use zeroize::Zeroizing;

const MAX_CAPTURE_BYTES: usize = 128 * 1024;
#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HarnessTimeoutPreset {
    pub label: &'static str,
    pub timeout_ms: u64,
}

pub const HARNESS_TIMEOUT_PRESETS: &[HarnessTimeoutPreset] = &[
    HarnessTimeoutPreset { label: "2m", timeout_ms: 120_000 },
    HarnessTimeoutPreset { label: "15m", timeout_ms: 900_000 },
    HarnessTimeoutPreset { label: "1h", timeout_ms: 3_600_000 },
    HarnessTimeoutPreset { label: "4h", timeout_ms: 14_400_000 },
    HarnessTimeoutPreset { label: "12h", timeout_ms: 43_200_000 },
    HarnessTimeoutPreset { label: "Unlimited", timeout_ms: 0 },
];

/// Resolves configured harness timeout.
/// `0` -> `None` (unlimited). Negative/invalid -> `Some(120_000)`. Positive -> clamped `[5_000, 2_147_000_000]`.
pub fn resolve_harness_timeout_ms(raw: Option<i64>) -> Option<u64> {
    match raw {
        None => Some(120_000),
        Some(0) => None,
        Some(v) if v < 0 => Some(120_000),
        Some(v) => Some((v as u64).clamp(5_000, 2_147_000_000)),
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredHarness {
    pub id: HarnessPreset,
    pub name: &'static str,
    pub binary: &'static str,
    pub found: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    pub supports_mcp_native: bool,
}

const KNOWN_HARNESSES: &[(HarnessPreset, &str, &str, bool)] = &[
    (HarnessPreset::Claude, "Claude Code CLI", "claude", true),
    (HarnessPreset::Codex, "OpenAI Codex CLI", "codex", true),
    (HarnessPreset::Antigravity, "Antigravity CLI (agy)", "agy", true),
    (HarnessPreset::Opencode, "OpenCode CLI", "opencode", true),
    (HarnessPreset::Gemini, "Gemini CLI", "gemini", true),
    (HarnessPreset::Copilot, "GitHub Copilot CLI", "copilot", false),
    (HarnessPreset::Aider, "Aider CLI", "aider", false),
    (HarnessPreset::Goose, "Goose CLI", "goose", true),
];

fn windows_candidate_rank(path: &Path) -> u8 {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("exe") => 0,
        Some("cmd") => 1,
        Some("bat") => 2,
        Some("com") => 3,
        Some(_) => 4,
        None => 5, // Extensionless npm POSIX shim lowest on Windows
    }
}

pub fn resolve_binary_path(command_or_path: &str) -> Option<PathBuf> {
    let trimmed = command_or_path.trim().trim_matches('"');
    if trimmed.is_empty() {
        return None;
    }

    let direct = Path::new(trimmed);
    if direct.components().count() > 1 || direct.is_absolute() {
        if direct.is_file() {
            return Some(direct.to_path_buf());
        }
        if cfg!(windows) {
            for ext in ["exe", "cmd", "bat"] {
                let with_ext = direct.with_extension(ext);
                if with_ext.is_file() {
                    return Some(with_ext);
                }
            }
        }
        return None;
    }

    // Fast, windowless PATH scan on Windows so startup CLI discovery never spawns `where.exe`
    #[cfg(target_os = "windows")]
    if let Some(path_os) = std::env::var_os("PATH") {
        let mut found: Vec<PathBuf> = Vec::new();
        let has_ext = Path::new(trimmed).extension().is_some();
        for dir in std::env::split_paths(&path_os) {
            if has_ext {
                let candidate = dir.join(trimmed);
                if candidate.is_file() {
                    found.push(candidate);
                }
            } else {
                for ext in ["exe", "cmd", "bat"] {
                    let candidate = dir.join(format!("{trimmed}.{ext}"));
                    if candidate.is_file() {
                        found.push(candidate);
                    }
                }
                let bare = dir.join(trimmed);
                if bare.is_file() {
                    found.push(bare);
                }
            }
        }
        if !found.is_empty() {
            found.sort_by_key(|p| windows_candidate_rank(p));
            return found.into_iter().next();
        }
    }

    // Never fall back to `where.exe` on Windows because `where.exe` searches CWD before PATH
    // (CWD binary hijacking). The explicit PATH walk above already checks all Windows extensions.
    if cfg!(windows) {
        return None;
    }

    let mut locate_cmd = std::process::Command::new("which");
    locate_cmd
        .arg(trimmed)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let output = locate_cmd.output().ok()?;

    if !output.status.success() {
        return None;
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut candidates: Vec<PathBuf> = stdout
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(PathBuf::from)
        .filter(|p| p.is_file())
        .collect();

    if cfg!(windows) {
        candidates.sort_by_key(|p| windows_candidate_rank(p));
    }
    candidates.into_iter().next()
}

async fn read_binary_version(path: &Path) -> (bool, Option<String>) {
    let mut cmd = build_platform_command(path, &["--version".to_string()]);
    cmd.kill_on_drop(true)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .stdin(Stdio::null());
    let fut = cmd.output();

    let Ok(Ok(out)) = tokio::time::timeout(Duration::from_secs(4), fut).await else {
        return (true, None);
    };
    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let lower = combined.to_lowercase();
    // Ignore Windows Store / shim stubs that print "was not found" and exit non-zero
    if !out.status.success()
        && (lower.contains("was not found")
            || lower.contains("not installed")
            || lower.contains("not recognized"))
    {
        return (false, None);
    }
    let first_line = combined
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .map(|l| l.chars().take(120).collect());
    (true, first_line)
}

pub async fn scan_local_harnesses() -> Vec<DiscoveredHarness> {
    let futs = KNOWN_HARNESSES.iter().map(|&(id, name, binary, mcp)| async move {
        let resolved = tokio::task::spawn_blocking(move || resolve_binary_path(binary))
            .await
            .ok()
            .flatten();
        let (found, version) = match &resolved {
            Some(p) => read_binary_version(p).await,
            None => (false, None),
        };
        DiscoveredHarness {
            id,
            name,
            binary,
            found,
            path: if found {
                resolved.map(|p| p.to_string_lossy().to_string())
            } else {
                None
            },
            version,
            supports_mcp_native: mcp,
        }
    });
    futures_util::future::join_all(futs).await
}

fn split_extra_args(raw: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;

    for ch in raw.chars() {
        match quote {
            Some(q) if ch == q => quote = None,
            Some(_) => cur.push(ch),
            None if ch == '"' || ch == '\'' => quote = Some(ch),
            None if ch.is_whitespace() => {
                if !cur.is_empty() {
                    args.push(std::mem::take(&mut cur));
                }
            }
            None => cur.push(ch),
        }
    }
    if !cur.is_empty() {
        args.push(cur);
    }
    args
}

fn validate_model_name(model: &str) -> Result<Option<String>, String> {
    let trimmed = model.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.len() > 128
        || !trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ':' | '/' | '@' | '-'))
    {
        return Err(format!("Invalid harness model override \"{trimmed}\"."));
    }
    Ok(Some(trimmed.to_string()))
}

fn is_windows_batch_path(binary_path: &Path) -> bool {
    cfg!(windows)
        && binary_path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| matches!(e.to_ascii_lowercase().as_str(), "cmd" | "bat"))
            .unwrap_or(false)
}

fn validate_windows_batch_args(binary_path: &Path, args: &[String]) -> Result<(), String> {
    if !is_windows_batch_path(binary_path) {
        return Ok(());
    }
    for arg in args {
        if arg
            .chars()
            .any(|c| matches!(c, '&' | '|' | '<' | '>' | '^' | '%' | '!' | '\r' | '\n' | '\0'))
        {
            return Err(
                "Blocked shell metacharacters in argument passed to Windows .cmd/.bat harness."
                    .into(),
            );
        }
    }
    Ok(())
}

/// Tokenizes `custom_command_template` BEFORE substituting placeholder values so spaces/quotes
/// inside `{goal}` or `{screenshot}` can never break argument boundaries or hijack token 0.
fn resolve_custom_command_tokens(
    cfg: &LocalHarnessProviderConfig,
    replacements: &[(&str, &str)],
) -> Result<(PathBuf, Vec<String>), String> {
    let raw_tokens = split_extra_args(&cfg.custom_command_template);
    let substitute = |tok: &str| -> String {
        let mut s = tok.to_string();
        for &(k, v) in replacements {
            s = s.replace(k, v);
        }
        s
    };

    if !cfg.binary_path.trim().is_empty() {
        let bin = resolve_configured_binary(cfg)?;
        let args = raw_tokens.into_iter().map(|t| substitute(&t)).collect();
        return Ok((bin, args));
    }

    let Some((first, rest)) = raw_tokens.split_first() else {
        return Err(
            "Custom harness requires either a Binary Override path or a non-empty Custom Command Template."
                .to_string(),
        );
    };
    if first.contains('{') || first.contains('}') {
        return Err(
            "Custom harness executable (token 0) cannot contain placeholder substitutions.".into(),
        );
    }
    let bin = resolve_binary_path(first).ok_or_else(|| {
        format!(
            "Custom harness executable \"{first}\" was not found on PATH. Set Binary Override or provide a full path."
        )
    })?;
    let args = rest.iter().map(|t| substitute(t)).collect();
    Ok((bin, args))
}

fn sweep_stale_tmp_files(tmp_dir: &Path) {
    if validate_dir_chain_no_disallowed_reparse(tmp_dir).is_err() {
        return;
    }
    let Ok(entries) = std::fs::read_dir(tmp_dir) else {
        return;
    };
    let cutoff = std::time::SystemTime::now()
        .checked_sub(Duration::from_secs(3600))
        .unwrap_or(std::time::UNIX_EPOCH);
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if is_path_symlink_or_reparse(&meta) {
            continue;
        }
        if meta.modified().is_ok_and(|m| m < cutoff) {
            if meta.is_file() {
                let _ = std::fs::remove_file(&path);
            } else if meta.is_dir()
                && path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with("agy-ws-") || n.starts_with("claude-mcp-"))
            {
                let _ = std::fs::remove_dir_all(&path);
            }
        }
    }
}

/// Parses `agy models` stdout lines (`<model-id>\t<display-name>`) into `DiscoveredModel` items.
pub fn parse_antigravity_models_output(raw: &str) -> Vec<DiscoveredModel> {
    let mut out = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty()
            || trimmed.to_ascii_lowercase().starts_with("fetching ")
            || trimmed.starts_with("---")
        {
            continue;
        }
        let (id_part, display_part) = if let Some((l, r)) = trimmed.split_once('\t') {
            (l.trim(), r.trim())
        } else if let Some(idx) = trimmed.find("  ") {
            (trimmed[..idx].trim(), trimmed[idx..].trim())
        } else {
            continue;
        };
        if id_part.is_empty()
            || id_part.len() > 128
            || !id_part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | ':' | '/'))
        {
            continue;
        }
        let display = if display_part.is_empty() {
            id_part.to_string()
        } else {
            display_part.to_string()
        };
        if !out.iter().any(|m: &DiscoveredModel| m.id == id_part) {
            out.push(DiscoveredModel {
                id: id_part.to_string(),
                display_name: display,
                created_at: None,
            });
        }
    }
    out
}

/// Runs `agy models` (with `CREATE_NO_WINDOW`, 6s timeout) to discover live models available on
/// the user's signed-in Antigravity CLI account.
pub async fn list_antigravity_models(
    binary_override: Option<&str>,
) -> Result<Vec<DiscoveredModel>, String> {
    let target = binary_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("agy")
        .to_string();
    let bin = tokio::task::spawn_blocking(move || resolve_binary_path(&target))
        .await
        .ok()
        .flatten()
        .ok_or_else(|| {
            "Antigravity CLI (`agy`) was not found on PATH. Install it or set Binary Override."
                .to_string()
        })?;
    let mut cmd = build_platform_command(&bin, &["models".to_string()]);
    cmd.kill_on_drop(true)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let out = tokio::time::timeout(Duration::from_secs(6), cmd.output())
        .await
        .map_err(|_| "Timed out running `agy models`.".to_string())?
        .map_err(|e| format!("Failed executing `agy models`: {e}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(format!(
            "`agy models` failed: {}",
            stderr.trim().chars().take(240).collect::<String>()
        ));
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    Ok(parse_antigravity_models_output(&stdout))
}

pub const ANTIGRAVITY_SESSION_SETTINGS_FILE: &str = "session-settings.json";

/// Builds an isolated, owner-restricted ephemeral workspace directory containing a local
/// `.agents/mcp_config.json` and ephemeral `session-settings.json` so `agy` mounts the VersyxDesk
/// Streamable HTTP MCP server with least-privilege `mcp(versyxdesk/*)` approval without modifying
/// the user's global `~/.gemini/config/mcp_config.json` or `~/.gemini/antigravity-cli/settings.json`.
pub fn prepare_antigravity_ephemeral_workspace(
    base_tmp_dir: &Path,
    mcp_url: &str,
    api_token: Option<&str>,
) -> Result<PathBuf, String> {
    prepare_antigravity_ephemeral_workspace_with_grant(base_tmp_dir, mcp_url, api_token, None)
}

/// Builds an isolated, owner-restricted ephemeral Antigravity workspace passing any per-run
/// `X-VersyxDesk-Agent-Grant` header (and optional `Authorization: Bearer` header) strictly inside
/// owner-only ACL config files rather than process command lines.
pub fn prepare_antigravity_ephemeral_workspace_with_grant(
    base_tmp_dir: &Path,
    mcp_url: &str,
    api_token: Option<&str>,
    agent_grant_token: Option<&str>,
) -> Result<PathBuf, String> {
    std::fs::create_dir_all(base_tmp_dir)
        .map_err(|e| format!("Failed creating temp directory: {e}"))?;
    validate_dir_chain_no_disallowed_reparse(base_tmp_dir)?;
    let ws_dir = base_tmp_dir.join(format!("agy-ws-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&ws_dir)
        .map_err(|e| format!("Failed creating ephemeral Antigravity workspace: {e}"))?;
    let mut rollback_guard = TempDirGuard(Some(ws_dir.clone()));

    let has_token = api_token.is_some_and(|t| !t.is_empty())
        || agent_grant_token.is_some_and(|t| !t.is_empty())
        || mcp_url.contains("/mcp/agent/");
    if let Err(err) = restrict_path_to_owner(&ws_dir) {
        if has_token {
            return Err(format!(
                "Refusing to write bearer or agent grant token to ephemeral Antigravity workspace without owner-only ACL: {err}"
            ));
        }
        tracing::warn!(
            "Failed restricting ephemeral Antigravity workspace ACL on {}: {err}",
            ws_dir.display()
        );
    }

    let mut headers = serde_json::Map::new();
    if let Some(tok) = api_token.filter(|t| !t.is_empty()) {
        headers.insert("Authorization".into(), json!(format!("Bearer {tok}")));
    }
    if let Some(grant) = agent_grant_token.filter(|t| !t.is_empty()) {
        headers.insert("X-VersyxDesk-Agent-Grant".into(), json!(grant));
    }
    let server_entry = if headers.is_empty() {
        json!({ "url": mcp_url })
    } else {
        json!({
            "url": mcp_url,
            "headers": headers,
        })
    };
    let mcp_cfg = json!({
        "mcpServers": {
            "versyxdesk": server_entry
        }
    });
    let mcp_cfg_bytes = serde_json::to_vec_pretty(&mcp_cfg)
        .map_err(|e| format!("Failed serializing Antigravity MCP config: {e}"))?;

    // Write only the canonical workspace `.agents/mcp_config.json` (writing a duplicate
    // `.agents/plugins/.../mcp_config.json` causes `agy` to initialize two MCP connections).
    let agents_dir = ws_dir.join(".agents");
    std::fs::create_dir_all(&agents_dir)
        .map_err(|e| format!("Failed creating ephemeral Antigravity .agents dir: {e}"))?;
    std::fs::write(agents_dir.join("mcp_config.json"), &mcp_cfg_bytes)
        .map_err(|e| format!("Failed writing ephemeral .agents/mcp_config.json: {e}"))?;

    // Ephemeral session-only settings passed via `--settings`: trust this ephemeral workspace,
    // pin default `agentMode` (`""`) + `toolPermission: "request-review"`, and auto-approve only
    // `versyxdesk/*` MCP tools while keeping local shell/file/other-MCP actions restricted
    // (VersyxDesk enforces Ask/Confirm/Autonomous server-side on `/mcp/agent`).
    let session_settings = json!({
        "trustedWorkspaces": [ws_dir.to_string_lossy().as_ref()],
        "agentMode": "",
        "toolPermission": "request-review",
        "permissions": {
            "allow": ["mcp(versyxdesk/*)"]
        }
    });
    let settings_bytes = serde_json::to_vec_pretty(&session_settings)
        .map_err(|e| format!("Failed serializing Antigravity session settings: {e}"))?;
    std::fs::write(ws_dir.join(ANTIGRAVITY_SESSION_SETTINGS_FILE), settings_bytes)
        .map_err(|e| format!("Failed writing ephemeral session-settings.json: {e}"))?;

    rollback_guard.0 = None;
    Ok(ws_dir)
}

/// Builds an isolated, owner-restricted ephemeral directory and `mcp.json` for Claude Code CLI.
/// Validates the parent directory chain for disallowed reparse points and applies owner-only ACLs
/// on the per-run subdirectory BEFORE writing any bearer or agent grant token to disk.
pub fn prepare_claude_ephemeral_mcp_config(
    base_tmp_dir: &Path,
    mcp_url: &str,
    api_token: Option<&str>,
    agent_grant_token: Option<&str>,
) -> Result<(PathBuf, PathBuf), String> {
    std::fs::create_dir_all(base_tmp_dir)
        .map_err(|e| format!("Failed creating temp directory: {e}"))?;
    validate_dir_chain_no_disallowed_reparse(base_tmp_dir)?;
    let cfg_dir = base_tmp_dir.join(format!("claude-mcp-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&cfg_dir)
        .map_err(|e| format!("Failed creating ephemeral Claude MCP dir: {e}"))?;
    let mut rollback_guard = TempDirGuard(Some(cfg_dir.clone()));

    let has_secret = api_token.is_some_and(|t| !t.is_empty())
        || agent_grant_token.is_some_and(|t| !t.is_empty())
        || mcp_url.contains("/mcp/agent/");
    if let Err(err) = restrict_path_to_owner(&cfg_dir) {
        if has_secret {
            return Err(format!(
                "Refusing to write Claude MCP config with bearer or agent grant token without owner-only ACL: {err}"
            ));
        }
        tracing::warn!(
            "Failed restricting ephemeral Claude MCP dir ACL on {}: {err}",
            cfg_dir.display()
        );
    }

    let mut headers = serde_json::Map::new();
    if let Some(tok) = api_token.filter(|t| !t.is_empty()) {
        headers.insert("Authorization".into(), json!(format!("Bearer {tok}")));
    }
    if let Some(grant) = agent_grant_token.filter(|t| !t.is_empty()) {
        headers.insert("X-VersyxDesk-Agent-Grant".into(), json!(grant));
    }
    let server_entry = if headers.is_empty() {
        json!({
            "type": "http",
            "url": mcp_url,
        })
    } else {
        json!({
            "type": "http",
            "url": mcp_url,
            "headers": headers,
        })
    };
    let mcp_cfg_json = json!({
        "mcpServers": {
            "versyxdesk": server_entry
        }
    });
    let cfg_bytes = serde_json::to_vec_pretty(&mcp_cfg_json)
        .map_err(|e| format!("Failed serializing Claude MCP config: {e}"))?;
    let cfg_path = cfg_dir.join("mcp.json");
    std::fs::write(&cfg_path, cfg_bytes)
        .map_err(|e| format!("Failed writing Claude MCP config: {e}"))?;

    rollback_guard.0 = None;
    Ok((cfg_dir, cfg_path))
}

/// Scrubs per-run agent grant tokens (exact match, `/mcp/agent/<hex>` URLs, and
/// `X-VersyxDesk-Agent-Grant` header echoes) plus any configured `VERSYXDESK_API_TOKEN` from
/// harness stdout/stderr, HUD events, and error strings so live secrets never leak into logs or UI.
pub fn scrub_harness_secrets(
    text: &str,
    grant_token: Option<&str>,
    api_token: Option<&str>,
) -> String {
    let mut out = text.to_string();
    if let Some(tok) = grant_token.filter(|t| !t.is_empty()) {
        out = out.replace(tok, "[REDACTED]");
    }
    if let Some(tok) = api_token.filter(|t| !t.is_empty()) {
        out = out.replace(tok, "[REDACTED]");
    }
    // Redact any `/mcp/agent/<16..=128 hex>` URL segment regardless of case or origin.
    const MARKER: &str = "/mcp/agent/";
    if out.contains(MARKER) {
        let mut scrubbed = String::with_capacity(out.len());
        let bytes = out.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            if out[i..].starts_with(MARKER) {
                scrubbed.push_str(MARKER);
                i += MARKER.len();
                let start = i;
                while i < bytes.len() && bytes[i].is_ascii_hexdigit() {
                    i += 1;
                }
                let hex_len = i - start;
                if (16..=128).contains(&hex_len) {
                    scrubbed.push_str("[REDACTED]");
                } else {
                    scrubbed.push_str(&out[start..i]);
                }
            } else if let Some(ch) = out[i..].chars().next() {
                scrubbed.push(ch);
                i += ch.len_utf8();
            } else {
                break;
            }
        }
        out = scrubbed;
    }
    out
}

fn build_platform_command(binary_path: &Path, args: &[String]) -> Command {
    let is_win_batch = is_windows_batch_path(binary_path);

    let mut cmd = if is_win_batch {
        let mut c = Command::new("cmd.exe");
        c.arg("/d").arg("/s").arg("/c").arg(binary_path);
        c.args(args);
        c
    } else {
        let mut c = Command::new(binary_path);
        c.args(args);
        c
    };
    #[cfg(target_os = "windows")]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

struct TempPathGuard(Option<PathBuf>);
impl Drop for TempPathGuard {
    fn drop(&mut self) {
        if let Some(ref p) = self.0 {
            let _ = std::fs::remove_file(p);
        }
    }
}

struct TempDirGuard(Option<PathBuf>);
impl Drop for TempDirGuard {
    fn drop(&mut self) {
        if let Some(ref p) = self.0 {
            let _ = std::fs::remove_dir_all(p);
        }
    }
}

async fn kill_process_tree(child: &mut Child) {
    if cfg!(windows)
        && let Some(pid) = child.id() {
            let mut tk = Command::new("taskkill.exe");
            tk.args(["/PID", &pid.to_string(), "/T", "/F"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            #[cfg(target_os = "windows")]
            {
                tk.creation_flags(CREATE_NO_WINDOW);
            }
            let _ = tokio::time::timeout(Duration::from_secs(4), tk.status()).await;
        }
    let _ = child.kill().await;
}

struct BoundedTail {
    buf: VecDeque<u8>,
    max_bytes: usize,
}

impl BoundedTail {
    fn new(max_bytes: usize) -> Self {
        Self {
            buf: VecDeque::with_capacity(max_bytes.min(16 * 1024)),
            max_bytes,
        }
    }

    fn push_str(&mut self, s: &str) {
        for &b in s.as_bytes() {
            if self.buf.len() >= self.max_bytes {
                self.buf.pop_front();
            }
            self.buf.push_back(b);
        }
    }

    fn into_string(self) -> String {
        let contiguous: Vec<u8> = self.buf.into_iter().collect();
        String::from_utf8_lossy(&contiguous).to_string()
    }
}

fn resolve_configured_binary(cfg: &LocalHarnessProviderConfig) -> Result<PathBuf, String> {
    let target = if !cfg.binary_path.trim().is_empty() {
        cfg.binary_path.trim()
    } else {
        cfg.harness.command_name()
    };
    resolve_binary_path(target).ok_or_else(|| {
        format!(
            "Local harness binary \"{target}\" was not found on PATH. Open Providers -> Local Harness to configure or verify installation."
        )
    })
}

fn is_conflicting_antigravity_flag(arg: &str) -> bool {
    let normalized = arg.trim();
    const CONFLICTS: &[&str] = &[
        "-p",
        "--print",
        "-print",
        "--prompt",
        "-prompt",
        "-i",
        "--prompt-interactive",
        "-prompt-interactive",
        "--input-format",
        "-input-format",
        "--output-format",
        "-output-format",
        "--settings",
        "-settings",
    ];
    CONFLICTS.iter().any(|&flag| {
        normalized == flag
            || normalized
                .strip_prefix(flag)
                .is_some_and(|rest| rest.starts_with('='))
    })
}

pub fn validate_antigravity_extra_args(extra: &[String]) -> Result<(), String> {
    for arg in extra {
        if is_conflicting_antigravity_flag(arg) {
            return Err(format!(
                "Conflicting Antigravity Extra CLI Arg \"{arg}\": VersyxDesk manages headless streaming (`--input-format`, `--output-format`, `-p`/`--print`/`--prompt`, `-i`/`--prompt-interactive`, `--settings`) automatically. Remove it from Extra CLI Args."
            ));
        }
    }
    Ok(())
}

/// Builds headless `agy` CLI flags using `stream-json` stdin/stdout transport and an ephemeral
/// session-only `--settings` file so prompts (including secret playbook parameters) never appear
/// in process `argv` and permissions stay scoped to `mcp(versyxdesk/*)`.
pub fn build_antigravity_mcp_args(
    settings_path: &Path,
    validated_model: Option<&str>,
    extra: &[String],
) -> Result<Vec<String>, String> {
    validate_antigravity_extra_args(extra)?;
    let mut args = vec![
        "--input-format".into(),
        "stream-json".into(),
        "--output-format".into(),
        "stream-json".into(),
        "--disable-slash-commands".into(),
        "--sandbox".into(),
        "--settings".into(),
        settings_path.to_string_lossy().to_string(),
    ];
    if let Some(m) = validated_model {
        args.extend(["--model".into(), m.to_string()]);
    }
    args.extend(extra.iter().cloned());
    Ok(args)
}

/// Encodes a prompt as a single NDJSON `user` event line for `agy --input-format stream-json`.
pub fn build_antigravity_stream_input(prompt: &str) -> Result<String, String> {
    let mut line = serde_json::to_string(&json!({
        "event": "user",
        "message": { "content": prompt }
    }))
    .map_err(|e| format!("Failed serializing Antigravity stream-json prompt: {e}"))?;
    line.push('\n');
    Ok(line)
}

fn append_bounded_str(dst: &mut String, chunk: &str, max_bytes: usize) {
    if dst.len() >= max_bytes {
        return;
    }
    let remaining = max_bytes - dst.len();
    if chunk.len() <= remaining {
        dst.push_str(chunk);
        return;
    }
    for ch in chunk.chars() {
        if dst.len() + ch.len_utf8() > max_bytes {
            break;
        }
        dst.push(ch);
    }
}

#[derive(Debug, Clone, Default)]
pub struct AntigravityStreamResult {
    pub status: String,
    pub response: String,
    pub error: Option<String>,
    pub denied_actions: Vec<String>,
}

/// Incremental parser for `agy --output-format stream-json` NDJSON stdout lines.
/// Parses each full line live (before `BoundedTail` truncation) so large tool payloads never drop
/// the terminal `result` event and the Agent HUD receives concise tool/response updates.
#[derive(Debug, Default)]
pub struct AntigravityStreamState {
    pub saw_json_event: bool,
    pub accumulated_text: String,
    pending_hud_line: String,
    pub terminal_result: Option<AntigravityStreamResult>,
}

impl AntigravityStreamState {
    fn flush_pending_hud(&mut self, hud_lines: &mut Vec<String>) {
        let trimmed = self.pending_hud_line.trim();
        if !trimmed.is_empty() {
            hud_lines.push(trimmed.chars().take(240).collect());
        }
        self.pending_hud_line.clear();
    }

    pub fn ingest_line(&mut self, raw_line: &str) -> Vec<String> {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            return Vec::new();
        }
        let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed) else {
            return vec![trimmed.chars().take(240).collect()];
        };
        let Some(event) = val.get("event").and_then(|v| v.as_str()) else {
            return Vec::new();
        };
        self.saw_json_event = true;
        let mut hud_lines = Vec::new();

        match event {
            "init" => {}
            "step_update" => {
                let Some(su) = val.get("step_update") else {
                    return hud_lines;
                };
                let step_type = su.get("step_type").and_then(|v| v.as_str()).unwrap_or("");
                let state = su.get("state").and_then(|v| v.as_str()).unwrap_or("");

                if step_type == "tool" {
                    let tool_name = su
                        .get("tool_name")
                        .and_then(|v| v.as_str())
                        .or_else(|| su.pointer("/tool_info/name").and_then(|v| v.as_str()))
                        .unwrap_or("tool");
                    let label = if tool_name == "call_mcp_tool" {
                        if let Some(mcp_tool) = su
                            .pointer("/tool_info/parameters/ToolName")
                            .and_then(|v| v.as_str())
                            .filter(|s| !s.is_empty())
                        {
                            match su
                                .pointer("/tool_info/parameters/ServerName")
                                .and_then(|v| v.as_str())
                                .filter(|s| !s.is_empty() && *s != "versyxdesk")
                            {
                                Some(srv) => format!("MCP: {srv}/{mcp_tool}"),
                                None => format!("MCP: {mcp_tool}"),
                            }
                        } else {
                            "MCP tool call".to_string()
                        }
                    } else {
                        format!("Tool: {tool_name}")
                    };

                    if state == "ACTIVE" {
                        hud_lines.push(label);
                    } else if state == "ERROR" {
                        if let Some(msg) = su
                            .pointer("/tool_info/error/message")
                            .and_then(|v| v.as_str())
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                        {
                            let short: String = msg.chars().take(180).collect();
                            hud_lines.push(format!("{label} failed: {short}"));
                        } else {
                            hud_lines.push(format!("{label} failed"));
                        }
                    }
                } else if step_type == "agent_response" {
                    if let Some(delta) = su.get("text_delta").and_then(|v| v.as_str())
                        && !delta.is_empty()
                    {
                        append_bounded_str(&mut self.accumulated_text, delta, MAX_CAPTURE_BYTES);
                        append_bounded_str(&mut self.pending_hud_line, delta, 4096);
                        while let Some(nl_idx) = self.pending_hud_line.find('\n') {
                            let line_part = self.pending_hud_line[..nl_idx].trim();
                            if !line_part.is_empty() {
                                hud_lines.push(line_part.chars().take(240).collect());
                            }
                            self.pending_hud_line.drain(..=nl_idx);
                        }
                    }
                    if state == "DONE" {
                        self.flush_pending_hud(&mut hud_lines);
                    }
                }
            }
            "result" => {
                self.flush_pending_hud(&mut hud_lines);
                let Some(res) = val.get("result") else {
                    return hud_lines;
                };
                let status = res
                    .get("status")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let response = res
                    .get("response")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let error = res
                    .get("error")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned);
                let denied_actions: Vec<String> = res
                    .get("denied_actions")
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|item| {
                                let act =
                                    item.get("action").and_then(|v| v.as_str()).unwrap_or("");
                                let disp = item
                                    .get("display_name")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("");
                                match (act.is_empty(), disp.is_empty()) {
                                    (false, false) => Some(format!("{act} ({disp})")),
                                    (false, true) => Some(act.to_string()),
                                    (true, false) => Some(disp.to_string()),
                                    (true, true) => None,
                                }
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                if !status.eq_ignore_ascii_case("SUCCESS")
                    && let Some(ref err) = error
                {
                    let short: String = err.chars().take(240).collect();
                    hud_lines.push(format!("Error: {short}"));
                }
                self.terminal_result = Some(AntigravityStreamResult {
                    status,
                    response,
                    error,
                    denied_actions,
                });
            }
            _ => {}
        }

        hud_lines
    }
}

/// Resolves the final text or actionable error from a completed `agy --output-format stream-json`
/// run, ensuring non-zero exits, `ERROR` result envelopes, and silent `denied_actions` never
/// masquerade as successful empty runs.
pub fn finalize_antigravity_stream_result(
    code: i32,
    state: &AntigravityStreamState,
    stdout: &str,
    stderr: &str,
) -> Result<String, String> {
    let stderr_trim = stderr.trim();

    if let Some(ref res) = state.terminal_result {
        if !res.status.eq_ignore_ascii_case("SUCCESS") {
            let detail = res
                .error
                .as_deref()
                .filter(|s| !s.is_empty())
                .or_else(|| (!stderr_trim.is_empty()).then_some(stderr_trim))
                .unwrap_or("Antigravity CLI run failed.");
            let detail_short: String = detail.chars().take(500).collect();
            return if code != 0 {
                Err(format!("Harness exited with code {code}: {detail_short}"))
            } else {
                Err(format!(
                    "Antigravity CLI ended with status {}: {detail_short}",
                    res.status
                ))
            };
        }

        let text = if !res.response.trim().is_empty() {
            res.response.trim()
        } else {
            state.accumulated_text.trim()
        };

        if !text.is_empty() && code == 0 {
            return Ok(text.to_string());
        }

        if text.is_empty() && !res.denied_actions.is_empty() {
            let denied = res.denied_actions.join(", ");
            let extra = if stderr_trim.is_empty() {
                String::new()
            } else {
                format!(" ({})", stderr_trim.chars().take(300).collect::<String>())
            };
            return Err(format!(
                "Antigravity CLI produced no output because headless permissions denied: {denied}.{extra}"
            ));
        }

        if code != 0 {
            let detail = res
                .error
                .as_deref()
                .filter(|s| !s.is_empty())
                .or_else(|| (!stderr_trim.is_empty()).then_some(stderr_trim))
                .or_else(|| (!text.is_empty()).then_some(text))
                .unwrap_or("Unknown error");
            return Err(format!(
                "Harness exited with code {code}: {}",
                detail.chars().take(500).collect::<String>()
            ));
        }

        return Ok("Harness (agy) finished cleanly.".to_string());
    }

    if code != 0 {
        let detail = if !stderr_trim.is_empty() {
            stderr_trim
        } else {
            stdout.trim()
        };
        return Err(format!(
            "Harness exited with code {code}: {}",
            detail.chars().take(500).collect::<String>()
        ));
    }

    if !state.accumulated_text.trim().is_empty() {
        return Ok(state.accumulated_text.trim().to_string());
    }
    if !state.saw_json_event && !stdout.trim().is_empty() {
        return Ok(stdout.trim().to_string());
    }
    Ok("Harness (agy) finished cleanly.".to_string())
}

pub type HarnessOutputCallback = Arc<dyn Fn(&str) + Send + Sync>;

async fn run_child_with_streaming(
    cmd: Command,
    stdin_prompt: Option<Zeroizing<String>>,
    timeout_ms: Option<u64>,
    on_output: Option<HarnessOutputCallback>,
    abort_rx: watch::Receiver<bool>,
) -> Result<(i32, String, String), String> {
    run_child_with_split_streaming(
        cmd,
        stdin_prompt,
        timeout_ms,
        on_output.clone(),
        on_output,
        abort_rx,
    )
    .await
}

async fn run_child_with_split_streaming(
    mut cmd: Command,
    stdin_prompt: Option<Zeroizing<String>>,
    timeout_ms: Option<u64>,
    on_stdout: Option<HarnessOutputCallback>,
    on_stderr: Option<HarnessOutputCallback>,
    mut abort_rx: watch::Receiver<bool>,
) -> Result<(i32, String, String), String> {
    cmd.kill_on_drop(true)
        .stdin(if stdin_prompt.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed spawning harness process: {e}"))?;

    // Spawn stdout & stderr readers BEFORE writing stdin to avoid OS pipe buffer deadlocks
    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let stdin_pipe = child.stdin.take();

    let mut stdout_task = tokio::spawn(async move {
        let mut tail = BoundedTail::new(MAX_CAPTURE_BYTES);
        if let Some(out) = stdout_pipe {
            let mut reader = BufReader::new(out).lines();
            while let Ok(Some(line)) = reader.next_line().await {
                tail.push_str(&line);
                tail.push_str("\n");
                if let Some(ref cb) = on_stdout {
                    cb(&line);
                }
            }
        }
        tail.into_string()
    });

    let mut stderr_task = tokio::spawn(async move {
        let mut tail = BoundedTail::new(MAX_CAPTURE_BYTES);
        if let Some(err) = stderr_pipe {
            let mut reader = BufReader::new(err).lines();
            while let Ok(Some(line)) = reader.next_line().await {
                tail.push_str(&line);
                tail.push_str("\n");
                if let Some(ref cb) = on_stderr {
                    cb(&line);
                }
            }
        }
        tail.into_string()
    });

    let stdin_task = match (stdin_prompt, stdin_pipe) {
        (Some(prompt), Some(mut stdin)) => Some(tokio::spawn(async move {
            let _ = stdin.write_all(prompt.as_bytes()).await;
            let _ = stdin.shutdown().await;
        })),
        _ => None,
    };

    let wait_res = tokio::select! {
        status_res = child.wait() => {
            Ok(status_res)
        }
        _ = async {
            loop {
                if *abort_rx.borrow() {
                    break;
                }
                if abort_rx.changed().await.is_err() {
                    std::future::pending::<()>().await;
                }
            }
        } => {
            kill_process_tree(&mut child).await;
            let _ = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
            Err("Stopped by user.".to_string())
        }
        _ = async {
            match timeout_ms {
                Some(ms) => tokio::time::sleep(Duration::from_millis(ms)).await,
                None => std::future::pending::<()>().await,
            }
        } => {
            kill_process_tree(&mut child).await;
            let _ = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
            Err(format!("Local harness timed out after {}s.", timeout_ms.unwrap_or(0) / 1000))
        }
    };

    if let Some(t) = stdin_task {
        t.abort();
    }
    let stdout_str = match tokio::time::timeout(Duration::from_millis(500), &mut stdout_task).await {
        Ok(Ok(s)) => s,
        _ => {
            stdout_task.abort();
            String::new()
        }
    };
    let stderr_str = match tokio::time::timeout(Duration::from_millis(500), &mut stderr_task).await {
        Ok(Ok(s)) => s,
        _ => {
            stderr_task.abort();
            String::new()
        }
    };

    match wait_res {
        Ok(Ok(status)) => Ok((status.code().unwrap_or(-1), stdout_str, stderr_str)),
        Ok(Err(e)) => Err(format!("Failed waiting for harness: {e}")),
        Err(reason) => Err(reason),
    }
}

pub async fn run_harness_step(
    ctx: &StepTurnContext,
    abort_rx: watch::Receiver<bool>,
) -> Result<ProviderTurnResult, String> {
    let cfg = CONFIG_STORE.get_config().providers.local_harness;
    if cfg.harness.is_mcp_only() {
        return Err(
            "Antigravity CLI (agy) runs exclusively in MCP Native mode so Antigravity remains the agent harness (Google Antigravity ToS Section 6). Switch Local Harness mode to MCP Native Tools."
                .into(),
        );
    }

    let tmp_dir = CONFIG_STORE.get_data_dir().join("tmp");
    let _ = std::fs::create_dir_all(&tmp_dir);
    sweep_stale_tmp_files(&tmp_dir);
    let shot_path = tmp_dir.join(format!("shot-{}.png", uuid::Uuid::new_v4()));
    let png_bytes = STANDARD
        .decode(&ctx.screenshot_base64)
        .map_err(|e| format!("Invalid screenshot base64: {e}"))?;
    std::fs::write(&shot_path, png_bytes)
        .map_err(|e| format!("Failed writing temp screenshot: {e}"))?;
    let _guard = TempPathGuard(Some(shot_path.clone()));

    let sys = build_desktop_system_prompt_for_ctx(ctx);
    let user_txt = build_turn_user_text(ctx);
    let full_prompt = format!(
        "{sys}\n\n{}\n\nScreenshot file path (inspect this image): {}\n\n{user_txt}",
        build_json_fallback_suffix_for_ctx(ctx),
        shot_path.display()
    );

    let extra = split_extra_args(&cfg.extra_args);
    let validated_model = validate_model_name(&cfg.model)?;
    let mut args = Vec::new();
    let stdin_prompt = Some(Zeroizing::new(full_prompt));

    let bin_path = if cfg.harness == HarnessPreset::Custom
        && !cfg.custom_command_template.trim().is_empty()
    {
        let shot_str = shot_path.to_string_lossy().to_string();
        let model_str = validated_model.as_deref().unwrap_or("");
        let (bin, tmpl_args) = resolve_custom_command_tokens(
            &cfg,
            &[
                ("{screenshot}", shot_str.as_str()),
                ("{image}", shot_str.as_str()),
                ("{model}", model_str),
                ("{goal}", ctx.goal.as_str()),
            ],
        )?;
        args.extend(tmpl_args);
        args.extend(extra);
        bin
    } else {
        let bin = resolve_configured_binary(&cfg)?;
        match cfg.harness {
            HarnessPreset::Claude => {
                args.extend([
                    "-p".into(),
                    "--output-format".into(),
                    "text".into(),
                    "--tools".into(),
                    String::new(),
                ]);
                if let Some(ref m) = validated_model {
                    args.extend(["--model".into(), m.clone()]);
                }
                args.extend(extra);
            }
            HarnessPreset::Codex => {
                args.extend([
                    "exec".into(),
                    "--skip-git-repo-check".into(),
                    "--sandbox".into(),
                    "read-only".into(),
                    "--image".into(),
                    shot_path.to_string_lossy().to_string(),
                ]);
                if let Some(ref m) = validated_model {
                    args.extend(["--model".into(), m.clone()]);
                }
                args.extend(extra);
                args.push("-".into());
            }
            HarnessPreset::Opencode => {
                args.extend(["run".into(), "--file".into(), shot_path.to_string_lossy().to_string()]);
                if let Some(ref m) = validated_model {
                    args.extend(["--model".into(), m.clone()]);
                }
                args.extend(extra);
            }
            _ => {
                args.extend(extra);
            }
        }
        bin
    };

    validate_windows_batch_args(&bin_path, &args)?;
    let timeout = resolve_harness_timeout_ms(Some(cfg.timeout_ms as i64));
    let cmd = build_platform_command(&bin_path, &args);
    let (code, stdout, stderr) =
        run_child_with_streaming(cmd, stdin_prompt, timeout, None, abort_rx).await?;

    if code != 0 && stdout.trim().is_empty() {
        return Err(format!(
            "Harness exited with code {code}: {}",
            stderr.trim().chars().take(400).collect::<String>()
        ));
    }

    let parsed = parse_json_action_from_text(&stdout, ctx.desktop_width, ctx.desktop_height);
    Ok(ProviderTurnResult {
        thought: parsed.as_ref().and_then(|(_, t)| t.clone()),
        assistant_text: if stdout.trim().is_empty() {
            None
        } else {
            Some(stdout.trim().to_string())
        },
        action: parsed.map(|(a, _)| a),
        raw_model: Some(if cfg.model.trim().is_empty() {
            format!("harness:{}", cfg.harness.command_name())
        } else {
            cfg.model.clone()
        }),
    })
}

/// Cooperative multi-agent context injected into a Local CLI Harness prompt so lead harnesses
/// know how to delegate via `desktop_spawn_agents` and spawned child harnesses stay scoped to
/// their assigned identity/workspace without attempting recursive spawning.
#[derive(Debug, Clone)]
pub struct HarnessCoopPromptContext {
    pub agent_label: String,
    pub agent_color: String,
    pub is_child: bool,
    pub has_secret_goal: bool,
    pub can_spawn_agents: bool,
    pub remaining_slots: usize,
    pub max_agents: u32,
    pub workspace_region: Option<ScreenRegion>,
    pub target_window: Option<AgentWindowTarget>,
    /// Optional bounded, XML-escaped prior thread history + quoted reply target.
    pub conversation_context: Option<String>,
}

#[allow(clippy::too_many_arguments)]
pub fn build_harness_mcp_prompt(
    session_id: &str,
    host_name: &str,
    desktop_width: u32,
    desktop_height: u32,
    goal: &str,
    mcp_url: &str,
    ask_only: bool,
    ui_automation_for_agent: bool,
) -> String {
    build_harness_mcp_prompt_with_coop(
        session_id,
        host_name,
        desktop_width,
        desktop_height,
        goal,
        mcp_url,
        ask_only,
        ui_automation_for_agent,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn build_harness_mcp_prompt_with_coop(
    session_id: &str,
    host_name: &str,
    desktop_width: u32,
    desktop_height: u32,
    goal: &str,
    mcp_url: &str,
    ask_only: bool,
    ui_automation_for_agent: bool,
    coop_ctx: Option<&HarnessCoopPromptContext>,
) -> String {
    let guidance = match (ask_only, ui_automation_for_agent) {
        (true, true) => "ASK-ONLY MODE: Inspect desktop_inspect_ui (semantic UI tree + OCR) and/or desktop_screenshot and answer the user's question WITHOUT performing mutating clicks/keys/typing.".to_string(),
        (true, false) => "ASK-ONLY MODE (UI Tree Off): Inspect desktop_screenshot (do not call desktop_inspect_ui) and answer the user's question WITHOUT performing mutating clicks/keys/typing.".to_string(),
        (false, true) => "Prefer desktop_inspect_ui + semantic actions (desktop_click_element / desktop_type_element) to inspect and target controls by nodeId or { role, name } with automatic local OCR fallback, alongside desktop_screenshot, desktop_click / desktop_action_sequence / desktop_paste / desktop_wait_for_change / desktop_hotkey to accomplish the goal, then verify on screen.".to_string(),
        (false, false) => "UI Tree Off: Use desktop_screenshot (with grid/region if needed; do not call desktop_inspect_ui), desktop_click / desktop_action_sequence / desktop_paste / desktop_wait_for_change / desktop_hotkey to accomplish the goal, then verify on screen.".to_string(),
    };
    let max_agents = coop_ctx
        .map(|c| c.max_agents)
        .unwrap_or_else(|| {
            CONFIG_STORE
                .get_config()
                .agent
                .max_agents_per_session
                .clamp(1, MAX_AGENTS_PER_SESSION_HARD_CAP)
        })
        .clamp(1, MAX_AGENTS_PER_SESSION_HARD_CAP);
    let mut lines = vec![
        format!(
            "You are operating a live remote Windows desktop (\"{host_name}\", {desktop_width}x{desktop_height}) via the VersyxDesk MCP server."
        ),
        format!("Active VersyxDesk sessionId: {session_id}"),
        format!("MCP URL: {mcp_url}"),
        guidance,
    ];
    if !ask_only {
        if let Some(ctx) = coop_ctx {
            if ctx.has_secret_goal {
                // Runs carrying secret parameters disallow multi-agent delegation and coordination
                // board writes — never prompt the model to call disabled tools.
                lines.push(format!(
                    "Secret Parameter Policy: You are running as \"{}\" with secret parameters. Multi-agent spawning and Shared Coordination Board writes are disabled on this run; pass expectedInputEpoch from desktop_screenshot / desktop_inspect_ui on mutating desktop actions.",
                    ctx.agent_label
                ));
            } else if ctx.is_child {
                let mut scope_parts = Vec::new();
                if let Some(r) = ctx.workspace_region {
                    scope_parts.push(format!(
                        "assigned workspaceRegion x={}, y={}, width={}, height={}",
                        r.x, r.y, r.width, r.height
                    ));
                }
                if let Some(ref tw) = ctx.target_window {
                    let t_label = tw
                        .title
                        .as_deref()
                        .or(tw.process_name.as_deref())
                        .unwrap_or("target window");
                    scope_parts.push(format!(
                        "assigned target window \"{t_label}\" (hwnd={}; call desktop_focus_window before typing/clicking)",
                        tw.hwnd
                    ));
                }
                let scope_note = if scope_parts.is_empty() {
                    String::new()
                } else {
                    format!(" Stay strictly within your {}.", scope_parts.join(" and "))
                };
                lines.push(format!(
                    "VersyxDesk Co-Agent Identity: You are co-agent \"{}\" working concurrently with peer VersyxDesk agents on this desktop.{scope_note} Pass agentLabel: \"{}\" and expectedInputEpoch from desktop_screenshot / desktop_inspect_ui on mutating desktop actions. Use desktop_coop_board (read/claim/post/done) to claim your target before editing and announce completion so peers do not collide. You are a depth-1 worker agent and cannot spawn further sub-agents.",
                    ctx.agent_label, ctx.agent_label
                ));
            } else if ctx.can_spawn_agents && ctx.remaining_slots > 0 && max_agents > 1 {
                lines.push(format!(
                    "VersyxDesk Multi-Agent Team Delegation: You are lead agent \"{}\" on a session allowing up to {max_agents} concurrent VersyxDesk Co-Agents ({} additional slot(s) currently free). Whenever the user asks to spawn/launch multiple VersyxDesk Co-Agents — or when the goal splits cleanly into independent parallel subtasks (separate form sections, windows/terminals, spreadsheet sections, or canvas regions) — call the `desktop_spawn_agents` MCP tool with an array of `{{ label, goal, workspaceRegion?, workspaceRegionName?, targetWindowHwnd?, maxSteps? }}` specs. Each spawned co-agent launches as a real concurrent VersyxDesk agent in the Active Agents roster sharing a fair FIFO input lease. Use desktop_list_windows / desktop_focus_window for separate windows, desktop_coop_board (read/post/claim/done — `read` also returns live `activeAgents` status) to coordinate without colliding, and pass expectedInputEpoch from desktop_screenshot / desktop_inspect_ui to guard against stale frames.",
                    ctx.agent_label, ctx.remaining_slots
                ));
            } else if max_agents > 1 {
                lines.push(format!(
                    "Cooperative Multi-Agent Support: This VersyxDesk session allows up to {max_agents} concurrent agents sharing a fair FIFO input lease. Use desktop_list_windows / desktop_focus_window to target separate windows, desktop_coop_board (read/post/claim/done) to coordinate without colliding, pass distinct agentLabel (and optional workspaceRegion) values, and pass expectedInputEpoch from desktop_screenshot / desktop_inspect_ui to guard against stale frames."
                ));
            }
        } else if max_agents > 1 {
            lines.push(format!(
                "Cooperative Multi-Agent Support: This VersyxDesk session allows up to {max_agents} concurrent subagents sharing a fair FIFO input lease. If you parallelize subtasks across subagents, use desktop_list_windows / desktop_focus_window to target separate windows, desktop_coop_board (read/post/claim/done) to coordinate without colliding, pass distinct agentLabel (and optional workspaceRegion) values, and pass expectedInputEpoch from desktop_screenshot / desktop_inspect_ui to guard against stale frames."
            ));
        }
    }
    if let Some(ctx) = coop_ctx
        && let Some(ref conv) = ctx.conversation_context
        && !conv.trim().is_empty()
    {
        lines.push(String::new());
        lines.push(conv.clone());
    }
    lines.push(String::new());
    lines.push(format!("User Goal: {goal}"));
    lines.join("\n")
}

#[allow(clippy::too_many_arguments)]
pub async fn run_harness_mcp_task(
    session_id: &str,
    host_name: &str,
    desktop_width: u32,
    desktop_height: u32,
    goal: &str,
    server_port: u16,
    ask_only: bool,
    ui_automation_for_agent: bool,
    on_output: Option<HarnessOutputCallback>,
    abort_rx: watch::Receiver<bool>,
) -> Result<String, String> {
    run_harness_mcp_task_with_coop(
        session_id,
        host_name,
        desktop_width,
        desktop_height,
        goal,
        server_port,
        None,
        None,
        ask_only,
        ui_automation_for_agent,
        on_output,
        abort_rx,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub async fn run_harness_mcp_task_with_coop(
    session_id: &str,
    host_name: &str,
    desktop_width: u32,
    desktop_height: u32,
    goal: &str,
    server_port: u16,
    grant_token: Option<&str>,
    coop_ctx: Option<&HarnessCoopPromptContext>,
    ask_only: bool,
    ui_automation_for_agent: bool,
    on_output: Option<HarnessOutputCallback>,
    abort_rx: watch::Receiver<bool>,
) -> Result<String, String> {
    let cfg = CONFIG_STORE.get_config().providers.local_harness;
    let display_mcp_url = format!("http://127.0.0.1:{server_port}/mcp?sessionId={session_id}");
    let clean_grant = grant_token.map(str::trim).filter(|s| !s.is_empty());
    let agent_header_mcp_url = format!("http://127.0.0.1:{server_port}/mcp/agent");
    // Path-scoped fallback URL used only by URL-only presets (`Opencode`, `Custom`).
    let agent_path_mcp_url: Option<Zeroizing<String>> = clean_grant
        .map(|tok| Zeroizing::new(format!("http://127.0.0.1:{server_port}/mcp/agent/{tok}")));
    let api_tok = std::env::var("VERSYXDESK_API_TOKEN")
        .ok()
        .filter(|t| !t.is_empty())
        .map(Zeroizing::new);

    let mcp_prompt = build_harness_mcp_prompt_with_coop(
        session_id,
        host_name,
        desktop_width,
        desktop_height,
        goal,
        &display_mcp_url,
        ask_only,
        ui_automation_for_agent,
        coop_ctx,
    );

    let extra = split_extra_args(&cfg.extra_args);
    let validated_model = validate_model_name(&cfg.model)?;
    let mut args = Vec::new();
    let mut _tmp_dir_guard = TempDirGuard(None);
    let mut cmd_cwd: Option<PathBuf> = None;
    // Never export a live grant token in `VERSYXDESK_MCP_URL` for presets that pass the grant via
    // headers (`Codex`, `Claude`, `Antigravity`). Only `Opencode` / `Custom` receive the path URL.
    let mut cmd_env: Vec<(&str, Zeroizing<String>)> = vec![
        ("VERSYXDESK_SESSION_ID", Zeroizing::new(session_id.to_string())),
    ];

    let bin_path = if cfg.harness == HarnessPreset::Custom
        && !cfg.custom_command_template.trim().is_empty()
    {
        let custom_mcp_url = agent_path_mcp_url
            .as_deref()
            .map(String::as_str)
            .unwrap_or(&display_mcp_url);
        cmd_env.push(("VERSYXDESK_MCP_URL", Zeroizing::new(custom_mcp_url.to_string())));
        if let Some(tok) = clean_grant {
            cmd_env.push(("VERSYXDESK_AGENT_GRANT", Zeroizing::new(tok.to_string())));
        }
        let model_str = validated_model.as_deref().unwrap_or("");
        let (bin, tmpl_args) = resolve_custom_command_tokens(
            &cfg,
            &[
                ("{mcp_url}", custom_mcp_url),
                ("{session_id}", session_id),
                ("{model}", model_str),
                ("{goal}", goal),
            ],
        )
        .map_err(|e| scrub_harness_secrets(&e, clean_grant, api_tok.as_deref().map(String::as_str)))?;
        args.extend(tmpl_args);
        args.extend(extra);
        bin
    } else {
        let bin = resolve_configured_binary(&cfg)?;
        match cfg.harness {
            HarnessPreset::Claude => {
                cmd_env.push(("VERSYXDESK_MCP_URL", Zeroizing::new(display_mcp_url.clone())));
                let tmp_dir = CONFIG_STORE.get_data_dir().join("tmp");
                let claude_url = if clean_grant.is_some() {
                    agent_header_mcp_url.clone()
                } else {
                    display_mcp_url.clone()
                };
                let api_tok_cl = api_tok.clone();
                let grant_cl = clean_grant.map(|s| Zeroizing::new(s.to_string()));
                let (cfg_dir, mcp_cfg_path) =
                    tokio::task::spawn_blocking(move || -> Result<(PathBuf, PathBuf), String> {
                        let _ = std::fs::create_dir_all(&tmp_dir);
                        sweep_stale_tmp_files(&tmp_dir);
                        prepare_claude_ephemeral_mcp_config(
                            &tmp_dir,
                            &claude_url,
                            api_tok_cl.as_deref().map(String::as_str),
                            grant_cl.as_deref().map(String::as_str),
                        )
                    })
                    .await
                    .map_err(|e| format!("Claude MCP setup task failed: {e}"))??;

                args.extend([
                    "-p".into(),
                    "--output-format".into(),
                    "text".into(),
                    "--mcp-config".into(),
                    mcp_cfg_path.to_string_lossy().to_string(),
                    "--allowedTools".into(),
                    "mcp__versyxdesk__*".into(),
                ]);
                if let Some(ref m) = validated_model {
                    args.extend(["--model".into(), m.clone()]);
                }
                args.extend(extra);
                _tmp_dir_guard = TempDirGuard(Some(cfg_dir));
            }
            HarnessPreset::Codex => {
                cmd_env.push(("VERSYXDESK_MCP_URL", Zeroizing::new(display_mcp_url.clone())));
                let codex_url = if let Some(tok) = clean_grant {
                    cmd_env.push(("VERSYXDESK_AGENT_GRANT", Zeroizing::new(tok.to_string())));
                    agent_header_mcp_url.as_str()
                } else {
                    display_mcp_url.as_str()
                };
                args.extend([
                    "exec".into(),
                    "--skip-git-repo-check".into(),
                    "--sandbox".into(),
                    "read-only".into(),
                    "-c".into(),
                    format!("mcp_servers.versyxdesk.url=\"{codex_url}\""),
                    "-c".into(),
                    "mcp_servers.versyxdesk.default_tools_approval_mode=\"approve\"".into(),
                ]);
                if clean_grant.is_some() {
                    args.extend([
                        "-c".into(),
                        "mcp_servers.versyxdesk.env_http_headers.X-VersyxDesk-Agent-Grant=\"VERSYXDESK_AGENT_GRANT\"".into(),
                    ]);
                }
                if api_tok.is_some() {
                    args.extend([
                        "-c".into(),
                        "mcp_servers.versyxdesk.bearer_token_env_var=\"VERSYXDESK_API_TOKEN\""
                            .into(),
                    ]);
                }
                if let Some(ref m) = validated_model {
                    args.extend(["--model".into(), m.clone()]);
                }
                args.extend(extra);
                args.push("-".into());
            }
            HarnessPreset::Antigravity => {
                validate_antigravity_extra_args(&extra)?;
                cmd_env.push(("VERSYXDESK_MCP_URL", Zeroizing::new(display_mcp_url.clone())));
                let tmp_dir = CONFIG_STORE.get_data_dir().join("tmp");
                let agy_url = if clean_grant.is_some() {
                    agent_header_mcp_url.clone()
                } else {
                    display_mcp_url.clone()
                };
                let api_tok_cl = api_tok.clone();
                let grant_cl = clean_grant.map(|s| Zeroizing::new(s.to_string()));
                let ws_dir = tokio::task::spawn_blocking(move || -> Result<PathBuf, String> {
                    let _ = std::fs::create_dir_all(&tmp_dir);
                    sweep_stale_tmp_files(&tmp_dir);
                    prepare_antigravity_ephemeral_workspace_with_grant(
                        &tmp_dir,
                        &agy_url,
                        api_tok_cl.as_deref().map(String::as_str),
                        grant_cl.as_deref().map(String::as_str),
                    )
                })
                .await
                .map_err(|e| format!("Antigravity MCP setup task failed: {e}"))??;
                let settings_path = ws_dir.join(ANTIGRAVITY_SESSION_SETTINGS_FILE);
                args.extend(build_antigravity_mcp_args(
                    &settings_path,
                    validated_model.as_deref(),
                    &extra,
                )?);
                cmd_cwd = Some(ws_dir.clone());
                _tmp_dir_guard = TempDirGuard(Some(ws_dir));
            }
            HarnessPreset::Opencode => {
                let opencode_url = agent_path_mcp_url
                    .as_deref()
                    .map(String::as_str)
                    .unwrap_or(&display_mcp_url);
                cmd_env.push(("VERSYXDESK_MCP_URL", Zeroizing::new(opencode_url.to_string())));
                if let Some(tok) = clean_grant {
                    cmd_env.push(("VERSYXDESK_AGENT_GRANT", Zeroizing::new(tok.to_string())));
                }
                args.push("run".into());
                if let Some(ref m) = validated_model {
                    args.extend(["--model".into(), m.clone()]);
                }
                args.extend(extra);
            }
            _ => {
                let fallback_url = agent_path_mcp_url
                    .as_deref()
                    .map(String::as_str)
                    .unwrap_or(&display_mcp_url);
                cmd_env.push(("VERSYXDESK_MCP_URL", Zeroizing::new(fallback_url.to_string())));
                if let Some(tok) = clean_grant {
                    cmd_env.push(("VERSYXDESK_AGENT_GRANT", Zeroizing::new(tok.to_string())));
                }
                args.extend(extra);
            }
        }
        bin
    };

    validate_windows_batch_args(&bin_path, &args)?;

    let timeout = resolve_harness_timeout_ms(Some(cfg.timeout_ms as i64));
    let mut cmd = build_platform_command(&bin_path, &args);
    if let Some(ref cwd) = cmd_cwd {
        cmd.current_dir(cwd);
    }
    for (k, v) in cmd_env.drain(..) {
        cmd.env(k, v.as_str());
    }

    let scrub_grant_arc: Option<Arc<Zeroizing<String>>> =
        clean_grant.map(|s| Arc::new(Zeroizing::new(s.to_string())));
    let scrub_api_arc: Option<Arc<Zeroizing<String>>> = api_tok.clone().map(Arc::new);
    let scrubbed_on_output: Option<HarnessOutputCallback> = on_output.map(|inner| {
        let g = scrub_grant_arc.clone();
        let a = scrub_api_arc.clone();
        let cb: HarnessOutputCallback = Arc::new(move |line: &str| {
            let safe = scrub_harness_secrets(
                line,
                g.as_deref().map(|s| s.as_str()),
                a.as_deref().map(|s| s.as_str()),
            );
            inner(&safe);
        });
        cb
    });

    let use_antigravity_stream = cfg.harness == HarnessPreset::Antigravity;
    let mcp_prompt = Zeroizing::new(mcp_prompt);
    let stdin_payload = if use_antigravity_stream {
        Zeroizing::new(build_antigravity_stream_input(&mcp_prompt).map_err(|e| {
            scrub_harness_secrets(&e, clean_grant, api_tok.as_deref().map(String::as_str))
        })?)
    } else {
        mcp_prompt
    };

    let (code, raw_stdout, raw_stderr, agy_stream_state) = if use_antigravity_stream {
        let state = Arc::new(std::sync::Mutex::new(AntigravityStreamState::default()));
        let state_out = state.clone();
        let hud_out = scrubbed_on_output.clone();
        let on_stdout: HarnessOutputCallback = Arc::new(move |line: &str| {
            let hud_lines = state_out
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .ingest_line(line);
            if let Some(ref cb) = hud_out {
                for hud_line in hud_lines {
                    cb(&hud_line);
                }
            }
        });
        let (code, out, err) = run_child_with_split_streaming(
            cmd,
            Some(stdin_payload),
            timeout,
            Some(on_stdout),
            scrubbed_on_output,
            abort_rx,
        )
        .await
        .map_err(|e| {
            scrub_harness_secrets(&e, clean_grant, api_tok.as_deref().map(String::as_str))
        })?;
        (code, out, err, Some(state))
    } else {
        let (code, out, err) = run_child_with_streaming(
            cmd,
            Some(stdin_payload),
            timeout,
            scrubbed_on_output,
            abort_rx,
        )
        .await
        .map_err(|e| {
            scrub_harness_secrets(&e, clean_grant, api_tok.as_deref().map(String::as_str))
        })?;
        (code, out, err, None)
    };

    let stdout = scrub_harness_secrets(
        &raw_stdout,
        clean_grant,
        api_tok.as_deref().map(String::as_str),
    );
    let stderr = scrub_harness_secrets(
        &raw_stderr,
        clean_grant,
        api_tok.as_deref().map(String::as_str),
    );

    if let Some(state_arc) = agy_stream_state {
        let state = state_arc.lock().unwrap_or_else(|e| e.into_inner());
        return match finalize_antigravity_stream_result(code, &state, &stdout, &stderr) {
            Ok(msg) => Ok(scrub_harness_secrets(
                &msg,
                clean_grant,
                api_tok.as_deref().map(String::as_str),
            )),
            Err(err) => Err(scrub_harness_secrets(
                &err,
                clean_grant,
                api_tok.as_deref().map(String::as_str),
            )),
        };
    }

    if code != 0 && stdout.trim().is_empty() {
        return Err(format!(
            "Harness exited with code {code}: {}",
            stderr.trim().chars().take(500).collect::<String>()
        ));
    }

    Ok(if stdout.trim().is_empty() {
        format!("Harness ({}) finished cleanly.", cfg.harness.command_name())
    } else {
        stdout.trim().to_string()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_agy_models_output_cleanly() {
        let sample = "\
Fetching available models...
gemini-4-neon-high\tGemini Neon (High)
gemini-4-carbon-medium\tGemini Carbon (Medium)
claude-sonnet-5-5-high  Claude Sonnet 5.5 (High)
invalid line without separator
";
        let models = parse_antigravity_models_output(sample);
        assert_eq!(models.len(), 3);
        assert_eq!(models[0].id, "gemini-4-neon-high");
        assert_eq!(models[0].display_name, "Gemini Neon (High)");
        assert_eq!(models[2].id, "claude-sonnet-5-5-high");
    }

    #[test]
    fn antigravity_ephemeral_workspace_writes_mcp_and_settings_and_cleans_up_on_drop() {
        let base = std::env::temp_dir().join(format!(
            "versyxdesk-agy-ws-test-{}",
            uuid::Uuid::new_v4()
        ));
        let grant_tok = "c".repeat(64);
        let ws = prepare_antigravity_ephemeral_workspace_with_grant(
            &base,
            "http://127.0.0.1:4680/mcp/agent",
            Some("demo-bearer-token"),
            Some(&grant_tok),
        )
        .expect("workspace created");

        // Must write only canonical `.agents/mcp_config.json` (no duplicate plugin directory).
        assert!(
            !ws.join(".agents/plugins/versyxdesk-session").exists(),
            "duplicate plugin dir must not be created alongside .agents/mcp_config.json"
        );

        let mcp_cfg: serde_json::Value = serde_json::from_slice(
            &std::fs::read(ws.join(".agents/mcp_config.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(
            mcp_cfg["mcpServers"]["versyxdesk"]["url"],
            "http://127.0.0.1:4680/mcp/agent"
        );
        assert_eq!(
            mcp_cfg["mcpServers"]["versyxdesk"]["headers"]["Authorization"],
            "Bearer demo-bearer-token"
        );
        assert_eq!(
            mcp_cfg["mcpServers"]["versyxdesk"]["headers"]["X-VersyxDesk-Agent-Grant"],
            grant_tok
        );

        let settings: serde_json::Value = serde_json::from_slice(
            &std::fs::read(ws.join(ANTIGRAVITY_SESSION_SETTINGS_FILE)).unwrap(),
        )
        .unwrap();
        assert_eq!(settings["agentMode"], "");
        assert_eq!(settings["toolPermission"], "request-review");
        assert_eq!(settings["permissions"]["allow"], json!(["mcp(versyxdesk/*)"]));
        assert_eq!(
            settings["trustedWorkspaces"],
            json!([ws.to_string_lossy().as_ref()])
        );

        let guard = TempDirGuard(Some(ws.clone()));
        drop(guard);
        assert!(!ws.exists(), "TempDirGuard must clean up ephemeral workspace on drop");

        // Also verify the 3-arg compatibility wrapper (no agent grant header).
        let ws_no_grant = prepare_antigravity_ephemeral_workspace(
            &base,
            "http://127.0.0.1:4680/mcp?sessionId=s1",
            None,
        )
        .expect("workspace without grant created");
        let mcp_no_grant: serde_json::Value = serde_json::from_slice(
            &std::fs::read(ws_no_grant.join(".agents/mcp_config.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(
            mcp_no_grant["mcpServers"]["versyxdesk"]["url"],
            "http://127.0.0.1:4680/mcp?sessionId=s1"
        );
        assert!(mcp_no_grant["mcpServers"]["versyxdesk"].get("headers").is_none());
        assert!(ws_no_grant.join(ANTIGRAVITY_SESSION_SETTINGS_FILE).is_file());
        drop(TempDirGuard(Some(ws_no_grant.clone())));
        assert!(!ws_no_grant.exists());

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn antigravity_mcp_args_use_stream_json_settings_and_reject_conflicts() {
        let settings_path = Path::new(r"C:\Temp\agy-ws-demo\session-settings.json");
        let extra = vec!["--effort".to_string(), "high".to_string(), "--print-timeout".to_string(), "15m".to_string()];
        let args = build_antigravity_mcp_args(
            settings_path,
            Some("gemini-4-neon-high"),
            &extra,
        )
        .expect("valid agy args");

        assert_eq!(
            args,
            vec![
                "--input-format",
                "stream-json",
                "--output-format",
                "stream-json",
                "--disable-slash-commands",
                "--sandbox",
                "--settings",
                r"C:\Temp\agy-ws-demo\session-settings.json",
                "--model",
                "gemini-4-neon-high",
                "--effort",
                "high",
                "--print-timeout",
                "15m",
            ]
        );
        assert!(!args.iter().any(|a| a == "-p" || a == "--mode" || a == "--dangerously-skip-permissions"));
        assert!(validate_windows_batch_args(Path::new(r"C:\Tools\agy.cmd"), &args).is_ok());

        for bad in [
            vec!["-p".into()],
            vec!["-p=hello".into()],
            vec!["--print".into(), "hi".into()],
            vec!["-print=hi".into()],
            vec!["--prompt".into(), "hi".into()],
            vec!["-i".into()],
            vec!["--prompt-interactive=hi".into()],
            vec!["--output-format".into(), "text".into()],
            vec!["--output-format=json".into()],
            vec!["-output-format=text".into()],
            vec!["--input-format".into(), "text".into()],
            vec!["--settings".into(), "custom.json".into()],
            vec!["--settings=custom.json".into()],
        ] {
            assert!(
                build_antigravity_mcp_args(settings_path, None, &bad).is_err(),
                "expected conflict error for extra args {bad:?}"
            );
        }
    }

    #[test]
    fn antigravity_stream_input_encodes_single_line_ndjson() {
        let prompt = "Line 1 \"quoted\" \\ path\nLine 2 — unicode & | > <\nUser Goal: demo";
        let encoded = build_antigravity_stream_input(prompt).expect("encoded");
        assert!(encoded.ends_with('\n'));
        let body = encoded.trim_end_matches('\n');
        assert!(!body.contains('\n'), "NDJSON event must be a single line");
        let parsed: serde_json::Value = serde_json::from_str(body).expect("valid json");
        assert_eq!(parsed["event"], "user");
        assert_eq!(parsed["message"]["content"], prompt);
    }

    #[test]
    fn antigravity_stream_parser_handles_success_large_tool_errors_and_denials() {
        // 1. Happy path with tool calls, huge tool payload > MAX_CAPTURE_BYTES, and final result
        let mut st = AntigravityStreamState::default();
        let mut hud = Vec::new();
        hud.extend(st.ingest_line(
            r#"{"event":"init","conversation_id":"c1","init":{"cwd":"C:\\tmp","tools":["call_mcp_tool"],"permission_mode":"request-review"}}"#,
        ));
        hud.extend(st.ingest_line(
            r#"{"event":"step_update","step_update":{"step_index":1,"state":"ACTIVE","step_type":"tool","tool_name":"call_mcp_tool","tool_info":{"name":"call_mcp_tool","parameters":{"ServerName":"versyxdesk","ToolName":"desktop_screenshot","Arguments":{}}}}}"#,
        ));
        let huge_output = "X".repeat(MAX_CAPTURE_BYTES + 32_768);
        let huge_tool_done = json!({
            "event": "step_update",
            "step_update": {
                "step_index": 1,
                "state": "DONE",
                "step_type": "tool",
                "tool_name": "call_mcp_tool",
                "tool_info": { "name": "call_mcp_tool", "output": huge_output }
            }
        })
        .to_string();
        hud.extend(st.ingest_line(&huge_tool_done));
        hud.extend(st.ingest_line(
            r#"{"event":"step_update","step_update":{"step_index":2,"state":"ACTIVE","step_type":"agent_response","text_delta":"Desktop shows "}}"#,
        ));
        hud.extend(st.ingest_line(
            r#"{"event":"step_update","step_update":{"step_index":2,"state":"DONE","step_type":"agent_response","text_delta":"Notepad.\n"}}"#,
        ));
        hud.extend(st.ingest_line(
            r#"{"event":"result","result":{"conversation_id":"c1","status":"SUCCESS","response":"Desktop shows Notepad.\n","num_turns":1}}"#,
        ));

        assert_eq!(hud, vec!["MCP: desktop_screenshot", "Desktop shows Notepad."]);
        let ok = finalize_antigravity_stream_result(0, &st, "", "").expect("success");
        assert_eq!(ok, "Desktop shows Notepad.");

        // 2. Non-zero exit with ERROR result envelope must fail even when stdout is non-empty JSON
        let mut err_st = AntigravityStreamState::default();
        let err_line = r#"{"event":"result","result":{"conversation_id":"","status":"ERROR","response":"","error":"invalid model selection: unknown-model"}}"#;
        let err_hud = err_st.ingest_line(err_line);
        assert!(err_hud.iter().any(|l| l.contains("invalid model selection")));
        let err = finalize_antigravity_stream_result(1, &err_st, err_line, "error: invalid model")
            .expect_err("must return Err on ERROR status");
        assert!(err.contains("Harness exited with code 1"));
        assert!(err.contains("invalid model selection"));

        // 3. Exit 0 with empty response and denied_actions must fail cleanly (never silent success)
        let mut denied_st = AntigravityStreamState::default();
        denied_st.ingest_line(
            r#"{"event":"step_update","step_update":{"step_index":1,"state":"ERROR","step_type":"tool","tool_name":"call_mcp_tool","tool_info":{"name":"call_mcp_tool","parameters":{"ServerName":"versyxdesk","ToolName":"desktop_screenshot"},"error":{"type":"TOOL_ERROR","message":"user denied permission"}}}}"#,
        );
        denied_st.ingest_line(
            r#"{"event":"result","result":{"conversation_id":"c2","status":"SUCCESS","response":"","denied_actions":[{"action":"mcp","display_name":"McpTool"}]}}"#,
        );
        let denied_err = finalize_antigravity_stream_result(
            0,
            &denied_st,
            "",
            "a tool required the \"mcp\" permission",
        )
        .expect_err("must surface headless permission denial");
        assert!(denied_err.contains("mcp (McpTool)"));
    }

    #[test]
    fn harness_coop_prompt_delegates_lead_scopes_child_and_batch_url_has_no_ampersand() {
        let lead_ctx = HarnessCoopPromptContext {
            agent_label: "Agent 1".into(),
            agent_color: "#22c55e".into(),
            is_child: false,
            has_secret_goal: false,
            can_spawn_agents: true,
            remaining_slots: 7,
            max_agents: 8,
            workspace_region: None,
            target_window: None,
            conversation_context: None,
        };
        let lead_prompt = build_harness_mcp_prompt_with_coop(
            "sess-1",
            "WORKSTATION-01",
            1920,
            1080,
            "Spawn 8 co-agents for balance ledger",
            "http://127.0.0.1:4680/mcp?sessionId=sess-1",
            false,
            true,
            Some(&lead_ctx),
        );
        assert!(lead_prompt.contains("desktop_spawn_agents"));
        assert!(lead_prompt.contains("7 additional slot(s)"));
        assert!(!lead_prompt.contains("/mcp/agent/"));

        let secret_ctx = HarnessCoopPromptContext {
            agent_label: "Agent 1".into(),
            agent_color: "#22c55e".into(),
            is_child: false,
            has_secret_goal: true,
            can_spawn_agents: false,
            remaining_slots: 7,
            max_agents: 8,
            workspace_region: None,
            target_window: None,
            conversation_context: None,
        };
        let secret_prompt = build_harness_mcp_prompt_with_coop(
            "sess-1",
            "WORKSTATION-01",
            1920,
            1080,
            "Sign in with secret",
            "http://127.0.0.1:4680/mcp?sessionId=sess-1",
            false,
            true,
            Some(&secret_ctx),
        );
        assert!(secret_prompt.contains("Secret Parameter Policy"));
        assert!(!secret_prompt.contains("desktop_spawn_agents"));
        assert!(!secret_prompt.contains("desktop_coop_board (read/post/claim/done)"));

        let child_ctx = HarnessCoopPromptContext {
            agent_label: "Assets Analyst".into(),
            agent_color: "#38bdf8".into(),
            is_child: true,
            has_secret_goal: false,
            can_spawn_agents: false,
            remaining_slots: 0,
            max_agents: 8,
            workspace_region: Some(ScreenRegion {
                x: 0,
                y: 0,
                width: 640,
                height: 720,
            }),
            target_window: Some(AgentWindowTarget {
                hwnd: 0x2004,
                title: Some("Excel — Ledger".into()),
                process_name: Some("EXCEL.EXE".into()),
            }),
            conversation_context: None,
        };
        let child_prompt = build_harness_mcp_prompt_with_coop(
            "sess-1",
            "WORKSTATION-01",
            1920,
            1080,
            "Fill Assets sheet",
            "http://127.0.0.1:4680/mcp?sessionId=sess-1",
            false,
            true,
            Some(&child_ctx),
        );
        assert!(child_prompt.contains("Assets Analyst"));
        assert!(child_prompt.contains("workspaceRegion x=0, y=0, width=640, height=720"));
        assert!(child_prompt.contains("hwnd=8196"));
        assert!(child_prompt.contains("cannot spawn further sub-agents"));
        assert!(!child_prompt.contains("call the `desktop_spawn_agents`"));

        // Header-based Codex args carry zero grant tokens in argv AND pass Windows `.cmd` guard cleanly.
        let codex_args = vec![
            "exec".to_string(),
            "--skip-git-repo-check".to_string(),
            "--sandbox".to_string(),
            "read-only".to_string(),
            "-c".to_string(),
            "mcp_servers.versyxdesk.url=\"http://127.0.0.1:4680/mcp/agent\"".to_string(),
            "-c".to_string(),
            "mcp_servers.versyxdesk.env_http_headers.X-VersyxDesk-Agent-Grant=\"VERSYXDESK_AGENT_GRANT\"".to_string(),
            "-c".to_string(),
            "mcp_servers.versyxdesk.bearer_token_env_var=\"VERSYXDESK_API_TOKEN\"".to_string(),
        ];
        assert!(
            validate_windows_batch_args(Path::new(r"C:\Tools\codex.cmd"), &codex_args).is_ok()
        );
    }

    #[test]
    fn claude_ephemeral_mcp_config_writes_headers_and_cleans_up_on_drop() {
        let base = std::env::temp_dir().join(format!(
            "versyxdesk-claude-cfg-test-{}",
            uuid::Uuid::new_v4()
        ));
        let grant_tok = "b".repeat(64);
        let (dir, file) = prepare_claude_ephemeral_mcp_config(
            &base,
            "http://127.0.0.1:4680/mcp/agent",
            Some("demo-api-token"),
            Some(&grant_tok),
        )
        .expect("claude config created");

        let parsed: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!(
            parsed["mcpServers"]["versyxdesk"]["url"],
            "http://127.0.0.1:4680/mcp/agent"
        );
        assert_eq!(
            parsed["mcpServers"]["versyxdesk"]["headers"]["Authorization"],
            "Bearer demo-api-token"
        );
        assert_eq!(
            parsed["mcpServers"]["versyxdesk"]["headers"]["X-VersyxDesk-Agent-Grant"],
            grant_tok
        );

        let guard = TempDirGuard(Some(dir.clone()));
        drop(guard);
        assert!(!dir.exists());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn scrub_harness_secrets_redacts_exact_and_path_tokens() {
        let grant = "a1b2c3d4".repeat(8);
        let other = "DEADBEEF".repeat(8);
        let api = "vxd-demo-api-secret";
        let raw = format!(
            "Failed connecting to http://127.0.0.1:4680/mcp/agent/{grant} and /mcp/agent/{other} with bearer {api} and raw {grant}"
        );
        let scrubbed = scrub_harness_secrets(&raw, Some(&grant), Some(api));
        assert!(!scrubbed.contains(&grant));
        assert!(!scrubbed.contains(&other));
        assert!(!scrubbed.contains(api));
        assert!(scrubbed.contains("/mcp/agent/[REDACTED]"));
    }
}
