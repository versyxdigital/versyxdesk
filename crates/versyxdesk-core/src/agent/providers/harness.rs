use crate::agent::providers::anthropic::DiscoveredModel;
use crate::agent::tools::{
    ProviderTurnResult, StepTurnContext, build_desktop_system_prompt_for_ctx,
    build_json_fallback_suffix_for_ctx, build_turn_user_text, parse_json_action_from_text,
};
use crate::desktop::coop::MAX_AGENTS_PER_SESSION_HARD_CAP;
use crate::desktop::native_proto::validate_dir_chain_no_disallowed_reparse;
use crate::store::config::{CONFIG_STORE, is_path_symlink_or_reparse, restrict_path_to_owner};
use crate::types::{HarnessPreset, LocalHarnessProviderConfig};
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
                    .is_some_and(|n| n.starts_with("agy-ws-"))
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

/// Builds an isolated, owner-restricted ephemeral workspace directory containing a local
/// `.agents/plugins/versyxdesk-session/{plugin.json,mcp_config.json}` (plus `.agents/mcp_config.json`)
/// so `agy -p` mounts the VersyxDesk Streamable HTTP MCP server for this run without modifying
/// the user's global `~/.gemini/config/mcp_config.json`.
pub fn prepare_antigravity_ephemeral_workspace(
    base_tmp_dir: &Path,
    mcp_url: &str,
    api_token: Option<&str>,
) -> Result<PathBuf, String> {
    std::fs::create_dir_all(base_tmp_dir)
        .map_err(|e| format!("Failed creating temp directory: {e}"))?;
    validate_dir_chain_no_disallowed_reparse(base_tmp_dir)?;
    let ws_dir = base_tmp_dir.join(format!("agy-ws-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&ws_dir)
        .map_err(|e| format!("Failed creating ephemeral Antigravity workspace: {e}"))?;
    let mut rollback_guard = TempDirGuard(Some(ws_dir.clone()));

    let has_token = api_token.is_some_and(|t| !t.is_empty());
    if let Err(err) = restrict_path_to_owner(&ws_dir) {
        if has_token {
            return Err(format!(
                "Refusing to write bearer token to ephemeral Antigravity workspace without owner-only ACL: {err}"
            ));
        }
        tracing::warn!(
            "Failed restricting ephemeral Antigravity workspace ACL on {}: {err}",
            ws_dir.display()
        );
    }

    let server_entry = if let Some(tok) = api_token.filter(|t| !t.is_empty()) {
        json!({
            "url": mcp_url,
            "headers": {
                "Authorization": format!("Bearer {tok}")
            }
        })
    } else {
        json!({ "url": mcp_url })
    };
    let mcp_cfg = json!({
        "mcpServers": {
            "versyxdesk": server_entry
        }
    });
    let mcp_cfg_bytes = serde_json::to_vec_pretty(&mcp_cfg)
        .map_err(|e| format!("Failed serializing Antigravity MCP config: {e}"))?;

    let agents_dir = ws_dir.join(".agents");
    let plugin_dir = agents_dir.join("plugins").join("versyxdesk-session");
    std::fs::create_dir_all(&plugin_dir)
        .map_err(|e| format!("Failed creating ephemeral Antigravity plugin dir: {e}"))?;

    let plugin_manifest = json!({ "name": "versyxdesk-session" });
    let manifest_bytes = serde_json::to_vec_pretty(&plugin_manifest)
        .map_err(|e| format!("Failed serializing Antigravity plugin manifest: {e}"))?;
    std::fs::write(plugin_dir.join("plugin.json"), manifest_bytes)
        .map_err(|e| format!("Failed writing ephemeral plugin.json: {e}"))?;
    std::fs::write(plugin_dir.join("mcp_config.json"), &mcp_cfg_bytes)
        .map_err(|e| format!("Failed writing ephemeral plugin mcp_config.json: {e}"))?;
    std::fs::write(agents_dir.join("mcp_config.json"), &mcp_cfg_bytes)
        .map_err(|e| format!("Failed writing ephemeral .agents/mcp_config.json: {e}"))?;

    rollback_guard.0 = None;
    Ok(ws_dir)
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

pub type HarnessOutputCallback = Arc<dyn Fn(&str) + Send + Sync>;

async fn run_child_with_streaming(
    mut cmd: Command,
    stdin_prompt: Option<String>,
    timeout_ms: Option<u64>,
    on_output: Option<HarnessOutputCallback>,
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

    let cb_out = on_output.clone();
    let mut stdout_task = tokio::spawn(async move {
        let mut tail = BoundedTail::new(MAX_CAPTURE_BYTES);
        if let Some(out) = stdout_pipe {
            let mut reader = BufReader::new(out).lines();
            while let Ok(Some(line)) = reader.next_line().await {
                tail.push_str(&line);
                tail.push_str("\n");
                if let Some(ref cb) = cb_out {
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
                if let Some(ref cb) = on_output {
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
    let stdin_prompt = Some(full_prompt);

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
    let guidance = match (ask_only, ui_automation_for_agent) {
        (true, true) => "ASK-ONLY MODE: Inspect desktop_inspect_ui (semantic UI tree + OCR) and/or desktop_screenshot and answer the user's question WITHOUT performing mutating clicks/keys/typing.".to_string(),
        (true, false) => "ASK-ONLY MODE (UI Tree Off): Inspect desktop_screenshot (do not call desktop_inspect_ui) and answer the user's question WITHOUT performing mutating clicks/keys/typing.".to_string(),
        (false, true) => "Prefer desktop_inspect_ui + semantic actions (desktop_click_element / desktop_type_element) to inspect and target controls by nodeId or { role, name } with automatic local OCR fallback, alongside desktop_screenshot, desktop_click / desktop_action_sequence / desktop_paste / desktop_wait_for_change / desktop_hotkey to accomplish the goal, then verify on screen.".to_string(),
        (false, false) => "UI Tree Off: Use desktop_screenshot (with grid/region if needed; do not call desktop_inspect_ui), desktop_click / desktop_action_sequence / desktop_paste / desktop_wait_for_change / desktop_hotkey to accomplish the goal, then verify on screen.".to_string(),
    };
    let max_agents = CONFIG_STORE
        .get_config()
        .agent
        .max_agents_per_session
        .clamp(1, MAX_AGENTS_PER_SESSION_HARD_CAP);
    let mut lines = vec![
        format!(
            "You are operating a live remote Windows desktop (\"{host_name}\", {desktop_width}x{desktop_height}) via the VersyxDesk MCP server."
        ),
        format!("Active VersyxDesk sessionId: {session_id}"),
        format!("MCP URL: {mcp_url}"),
        guidance,
    ];
    if !ask_only && max_agents > 1 {
        lines.push(format!(
            "Cooperative Multi-Agent Support: This VersyxDesk session allows up to {max_agents} concurrent subagents sharing a fair FIFO input lease. If you parallelize subtasks across subagents, use desktop_list_windows / desktop_focus_window to target separate windows, desktop_coop_board (read/post/claim/done) to coordinate without colliding, pass distinct agentLabel (and optional workspaceRegion) values, and pass expectedInputEpoch from desktop_screenshot / desktop_inspect_ui to guard against stale frames."
        ));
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
    let cfg = CONFIG_STORE.get_config().providers.local_harness;
    let mcp_url = format!("http://127.0.0.1:{server_port}/mcp?sessionId={session_id}");

    let mcp_prompt = build_harness_mcp_prompt(
        session_id,
        host_name,
        desktop_width,
        desktop_height,
        goal,
        &mcp_url,
        ask_only,
        ui_automation_for_agent,
    );

    let extra = split_extra_args(&cfg.extra_args);
    let validated_model = validate_model_name(&cfg.model)?;
    let mut args = Vec::new();
    let mut _tmp_mcp_guard = TempPathGuard(None);
    let mut _tmp_dir_guard = TempDirGuard(None);
    let mut cmd_cwd: Option<PathBuf> = None;
    let mut cmd_env: Vec<(&str, String)> = vec![
        ("VERSYXDESK_MCP_URL", mcp_url.clone()),
        ("VERSYXDESK_SESSION_ID", session_id.to_string()),
    ];

    let bin_path = if cfg.harness == HarnessPreset::Custom
        && !cfg.custom_command_template.trim().is_empty()
    {
        let model_str = validated_model.as_deref().unwrap_or("");
        let (bin, tmpl_args) = resolve_custom_command_tokens(
            &cfg,
            &[
                ("{mcp_url}", mcp_url.as_str()),
                ("{session_id}", session_id),
                ("{model}", model_str),
                ("{goal}", goal),
            ],
        )?;
        args.extend(tmpl_args);
        args.extend(extra);
        bin
    } else {
        let bin = resolve_configured_binary(&cfg)?;
        match cfg.harness {
            HarnessPreset::Claude => {
                let tmp_dir = CONFIG_STORE.get_data_dir().join("tmp");
                let mcp_url_cl = mcp_url.clone();
                let mcp_cfg_path = tokio::task::spawn_blocking(move || -> Result<PathBuf, String> {
                    let _ = std::fs::create_dir_all(&tmp_dir);
                    sweep_stale_tmp_files(&tmp_dir);
                    let path = tmp_dir.join(format!("mcp-{}.json", uuid::Uuid::new_v4()));
                    let mcp_cfg_json = json!({
                        "mcpServers": {
                            "versyxdesk": {
                                "type": "http",
                                "url": mcp_url_cl,
                            }
                        }
                    });
                    std::fs::write(&path, serde_json::to_string_pretty(&mcp_cfg_json).unwrap())
                        .map_err(|e| format!("Failed writing Claude MCP config: {e}"))?;
                    Ok(path)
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
                _tmp_mcp_guard = TempPathGuard(Some(mcp_cfg_path));
            }
            HarnessPreset::Codex => {
                args.extend([
                    "exec".into(),
                    "--skip-git-repo-check".into(),
                    "--sandbox".into(),
                    "read-only".into(),
                    "-c".into(),
                    format!("mcp_servers.versyxdesk.url=\"{mcp_url}\""),
                    "-c".into(),
                    "mcp_servers.versyxdesk.default_tools_approval_mode=\"approve\"".into(),
                ]);
                if let Some(ref m) = validated_model {
                    args.extend(["--model".into(), m.clone()]);
                }
                args.extend(extra);
                args.push("-".into());
            }
            HarnessPreset::Antigravity => {
                let tmp_dir = CONFIG_STORE.get_data_dir().join("tmp");
                let mcp_url_cl = mcp_url.clone();
                let api_tok = std::env::var("VERSYXDESK_API_TOKEN")
                    .ok()
                    .filter(|t| !t.is_empty());
                let ws_dir = tokio::task::spawn_blocking(move || -> Result<PathBuf, String> {
                    let _ = std::fs::create_dir_all(&tmp_dir);
                    sweep_stale_tmp_files(&tmp_dir);
                    prepare_antigravity_ephemeral_workspace(
                        &tmp_dir,
                        &mcp_url_cl,
                        api_tok.as_deref(),
                    )
                })
                .await
                .map_err(|e| format!("Antigravity MCP setup task failed: {e}"))??;
                args.extend([
                    "-p".into(),
                    "--output-format".into(),
                    "text".into(),
                    "--disable-slash-commands".into(),
                    "--sandbox".into(),
                ]);
                if ask_only {
                    args.extend(["--mode".into(), "plan".into()]);
                } else {
                    args.push("--dangerously-skip-permissions".into());
                }
                if let Some(ref m) = validated_model {
                    args.extend(["--model".into(), m.clone()]);
                }
                args.extend(extra);
                cmd_cwd = Some(ws_dir.clone());
                _tmp_dir_guard = TempDirGuard(Some(ws_dir));
            }
            HarnessPreset::Opencode => {
                args.push("run".into());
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
    let mut cmd = build_platform_command(&bin_path, &args);
    if let Some(ref cwd) = cmd_cwd {
        cmd.current_dir(cwd);
    }
    for (k, v) in cmd_env.drain(..) {
        cmd.env(k, v);
    }

    let (code, stdout, stderr) =
        run_child_with_streaming(cmd, Some(mcp_prompt), timeout, on_output, abort_rx).await?;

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
    fn antigravity_ephemeral_workspace_writes_plugin_and_cleans_up_on_drop() {
        let base = std::env::temp_dir().join(format!(
            "versyxdesk-agy-ws-test-{}",
            uuid::Uuid::new_v4()
        ));
        let ws = prepare_antigravity_ephemeral_workspace(
            &base,
            "http://127.0.0.1:4680/mcp?sessionId=s1",
            Some("demo-bearer-token"),
        )
        .expect("workspace created");

        let plugin_manifest: serde_json::Value = serde_json::from_slice(
            &std::fs::read(ws.join(".agents/plugins/versyxdesk-session/plugin.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(plugin_manifest["name"], "versyxdesk-session");

        let mcp_cfg: serde_json::Value = serde_json::from_slice(
            &std::fs::read(ws.join(".agents/plugins/versyxdesk-session/mcp_config.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(
            mcp_cfg["mcpServers"]["versyxdesk"]["url"],
            "http://127.0.0.1:4680/mcp?sessionId=s1"
        );
        assert_eq!(
            mcp_cfg["mcpServers"]["versyxdesk"]["headers"]["Authorization"],
            "Bearer demo-bearer-token"
        );

        let guard = TempDirGuard(Some(ws.clone()));
        drop(guard);
        assert!(!ws.exists(), "TempDirGuard must clean up ephemeral workspace on drop");
        let _ = std::fs::remove_dir_all(&base);
    }
}
