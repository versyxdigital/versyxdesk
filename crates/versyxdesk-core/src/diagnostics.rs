use crate::desktop::dvr_export::is_ffmpeg_available;
use crate::desktop::native_proto::{
    sanitize_native_filename, validate_dir_chain_no_disallowed_reparse,
};
use crate::desktop::session_manager::commit_part_file_collision_safe;
use crate::store::config::{CONFIG_STORE, restrict_path_to_owner};
use crate::types::{
    HostProtocol, HostPublicConfig, Playbook, ProviderId, SanitizedConfig, SessionInfo,
};
use chrono::Utc;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::Write as _;
use std::net::IpAddr;
use std::path::{Path, PathBuf};

/// Supported MCP client configuration snippet targets in the Help / MCP Quick-Setup drawer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpClientKind {
    ClaudeCode,
    OpenAiCodex,
    Cursor,
    Antigravity,
}

impl McpClientKind {
    pub const ALL: [Self; 4] = [
        Self::ClaudeCode,
        Self::OpenAiCodex,
        Self::Cursor,
        Self::Antigravity,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::ClaudeCode => "Claude Code",
            Self::OpenAiCodex => "OpenAI Codex",
            Self::Cursor => "Cursor",
            Self::Antigravity => "Antigravity",
        }
    }

    pub fn format_badge(self) -> &'static str {
        match self {
            Self::ClaudeCode => "CLI",
            Self::OpenAiCodex => "TOML",
            Self::Cursor => "JSON",
            Self::Antigravity => "JSON",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Self::ClaudeCode => "Run in PowerShell, cmd.exe, or your terminal to register VersyxDesk as a Streamable HTTP MCP server.",
            Self::OpenAiCodex => "Add to ~/.codex/config.toml (or pass via `codex exec -c ...`).",
            Self::Cursor => "Add to ~/.cursor/mcp.json (or project .cursor/mcp.json).",
            Self::Antigravity => {
                "Add to ~/.gemini/config/mcp_config.json (or run `agy mcp add --type http versyxdesk <url>`)."
            }
        }
    }
}

/// Formats a host/IP + port for HTTP URLs and diagnostics display:
/// - Maps wildcard bind addresses (`0.0.0.0` -> `127.0.0.1`, `::` / `[::]` -> `[::1]`) when
///   `resolve_wildcard` is true so client URLs & local health probes target the reachable loopback.
/// - Properly brackets raw IPv6 literals (`::1` -> `[::1]:4680`).
pub fn format_http_host_port(raw_host: &str, port: u16, resolve_wildcard: bool) -> String {
    let trimmed = raw_host.trim();
    let unbracketed = trimmed
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(trimmed);
    if unbracketed.is_empty() {
        return format!("127.0.0.1:{port}");
    }
    if let Ok(ip) = unbracketed.parse::<IpAddr>() {
        if resolve_wildcard && ip.is_unspecified() {
            return match ip {
                IpAddr::V4(_) => format!("127.0.0.1:{port}"),
                IpAddr::V6(_) => format!("[::1]:{port}"),
            };
        }
        return match ip {
            IpAddr::V4(v4) => format!("{v4}:{port}"),
            IpAddr::V6(v6) => format!("[{v6}]:{port}"),
        };
    }
    if unbracketed.contains(':') {
        format!("[{unbracketed}]:{port}")
    } else {
        format!("{unbracketed}:{port}")
    }
}

/// Formats the reachable HTTP base URL for the embedded VersyxDesk server.
pub fn format_local_http_base_url(bind_host: &str, server_port: u16) -> String {
    format!(
        "http://{}",
        format_http_host_port(bind_host, server_port, true)
    )
}

/// Renders a ready-to-paste MCP client configuration snippet dynamically bound to `bind_host` and
/// `server_port`. When `api_token_configured` is true, inserts a safe
/// `<YOUR_VERSYXDESK_API_TOKEN>` placeholder — NEVER embeds the real `VERSYXDESK_API_TOKEN` value.
pub fn render_mcp_setup_snippet(
    client: McpClientKind,
    bind_host: &str,
    server_port: u16,
    api_token_configured: bool,
) -> String {
    let url = format!("{}/mcp", format_local_http_base_url(bind_host, server_port));
    match client {
        McpClientKind::ClaudeCode => {
            // Single-line command works identically across PowerShell, cmd.exe, bash, and zsh.
            if api_token_configured {
                format!(
                    "claude mcp add --transport http versyxdesk {url} --header \"Authorization: Bearer <YOUR_VERSYXDESK_API_TOKEN>\""
                )
            } else {
                format!("claude mcp add --transport http versyxdesk {url}")
            }
        }
        McpClientKind::OpenAiCodex => {
            if api_token_configured {
                format!(
                    "[mcp_servers.versyxdesk]\nurl = \"{url}\"\nhttp_headers = {{ Authorization = \"Bearer <YOUR_VERSYXDESK_API_TOKEN>\" }}"
                )
            } else {
                format!("[mcp_servers.versyxdesk]\nurl = \"{url}\"")
            }
        }
        McpClientKind::Cursor => {
            let server = if api_token_configured {
                serde_json::json!({
                    "url": url,
                    "headers": {
                        "Authorization": "Bearer <YOUR_VERSYXDESK_API_TOKEN>"
                    }
                })
            } else {
                serde_json::json!({ "url": url })
            };
            serde_json::to_string_pretty(&serde_json::json!({
                "mcpServers": {
                    "versyxdesk": server
                }
            }))
            .unwrap_or_default()
        }
        McpClientKind::Antigravity => {
            let server = if api_token_configured {
                serde_json::json!({
                    "url": url,
                    "headers": {
                        "Authorization": "Bearer <YOUR_VERSYXDESK_API_TOKEN>"
                    }
                })
            } else {
                serde_json::json!({ "url": url })
            };
            serde_json::to_string_pretty(&serde_json::json!({
                "mcpServers": {
                    "versyxdesk": server
                }
            }))
            .unwrap_or_default()
        }
    }
}

/// Controls redaction strictness when generating a diagnostics bundle.
/// Secret values (passwords, API keys, OAuth tokens, access tokens, bearer tokens, clipboard
/// content, screenshots, PII emails, and playbook prompts) are ALWAYS excluded regardless of
/// `mask_hosts`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiagnosticsOptions {
    /// When `true` (default, recommended for public GitHub issues), replaces host names/IPs with
    /// deterministic `host-1`, `host-2` aliases and masks custom non-default provider URLs & bind
    /// addresses.
    pub mask_hosts: bool,
}

impl Default for DiagnosticsOptions {
    fn default() -> Self {
        Self { mask_hosts: true }
    }
}

/// Non-secret runtime environment metadata collected for diagnostics reporting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiagnosticsEnvironment {
    pub app_version: String,
    pub os_info: String,
    pub bind_host: String,
    pub server_port: u16,
    /// Presence boolean ONLY — never stores or serializes the token string itself.
    pub api_token_configured: bool,
    pub allowed_hosts_count: usize,
    pub ffmpeg_available: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiagnosticsSummary {
    pub saved_hosts: usize,
    pub active_sessions: usize,
    pub connected_sessions: usize,
    pub saved_playbooks: usize,
    pub active_provider: String,
    pub api_token_configured: bool,
    pub ffmpeg_available: bool,
}

#[derive(Debug, Clone)]
pub struct DiagnosticsBundle {
    pub filename: String,
    pub markdown: String,
    pub summary: DiagnosticsSummary,
}

/// Detects whether `VERSYXDESK_API_TOKEN` is active in the environment using the exact same
/// non-empty check as `security_guard_middleware` (never reading or exposing the secret value).
pub fn is_api_token_configured() -> bool {
    std::env::var("VERSYXDESK_API_TOKEN")
        .ok()
        .is_some_and(|v| !v.is_empty())
}

pub fn allowed_hosts_env_count() -> usize {
    std::env::var("VERSYXDESK_ALLOWED_HOSTS")
        .ok()
        .map(|raw| {
            raw.split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .count()
        })
        .unwrap_or(0)
}

/// Captures safe, non-secret runtime metadata for the diagnostics builder using a pre-probed
/// `ffmpeg_available` boolean so UI render passes never touch disk or spawn processes.
pub fn detect_runtime_environment_with_ffmpeg(
    bind_host: &str,
    server_port: u16,
    ffmpeg_available: bool,
) -> DiagnosticsEnvironment {
    DiagnosticsEnvironment {
        app_version: crate::core_version().to_string(),
        os_info: format!("{} ({})", std::env::consts::OS, std::env::consts::ARCH),
        bind_host: bind_host.trim().to_string(),
        server_port,
        api_token_configured: is_api_token_configured(),
        allowed_hosts_count: allowed_hosts_env_count(),
        ffmpeg_available,
    }
}

/// Captures safe, non-secret runtime metadata for the diagnostics builder (probes `ffmpeg` on PATH;
/// call only off the UI thread).
pub fn detect_runtime_environment(bind_host: &str, server_port: u16) -> DiagnosticsEnvironment {
    detect_runtime_environment_with_ffmpeg(bind_host, server_port, is_ffmpeg_available())
}

fn is_loopback_bind(host: &str) -> bool {
    matches!(
        host.trim().to_ascii_lowercase().as_str(),
        "127.0.0.1" | "localhost" | "::1" | "[::1]"
    )
}

/// Strips control/BiDi/line-separator characters and neutralizes Markdown table/code punctuation
/// (`|`, `` ` ``) so untrusted strings cannot break GFM tables or spoof visual order.
fn sanitize_md_cell(raw: &str, max_chars: usize) -> String {
    let mut out = String::with_capacity(raw.len().min(max_chars));
    let mut count = 0usize;
    for ch in raw.chars() {
        if count >= max_chars {
            break;
        }
        if ch.is_control()
            || matches!(
                ch,
                '\u{2028}'
                    | '\u{2029}'
                    | '\u{202A}'..='\u{202E}'
                    | '\u{2066}'..='\u{2069}'
                    | '\u{200E}'
                    | '\u{200F}'
                    | '\u{061C}'
            )
        {
            continue;
        }
        match ch {
            // Replace '|' with '/' rather than '\|' so trailing backslashes (`\|`) cannot escape
            // the backslash and split GFM table cells.
            '|' => out.push('/'),
            '`' => out.push('\''),
            _ => out.push(ch),
        }
        count += 1;
    }
    let trimmed = out.trim();
    if trimmed.is_empty() {
        "—".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Strictly parses a provider endpoint URL via `url::Url`, never leaking credentials (`user:pass@`),
/// query strings (`?api_key=...`), paths, malformed schemeless strings, or non-HTTP(S) schemes.
fn sanitize_url_for_diag(raw: &str, default_url: &str, mask_hosts: bool) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case(default_url) {
        return "default".to_string();
    }
    let Ok(parsed) = url::Url::parse(trimmed) else {
        return "custom ([masked])".to_string();
    };
    let scheme = parsed.scheme();
    if !matches!(scheme, "http" | "https") {
        return "custom ([masked])".to_string();
    }
    if mask_hosts {
        return format!("custom ({scheme}://[masked])");
    }
    let Some(host) = parsed.host_str() else {
        return format!("custom ({scheme}://[masked])");
    };
    let safe_host = sanitize_md_cell(host, 80);
    match parsed.port() {
        Some(p) => format!("{scheme}://{safe_host}:{p}"),
        None => format!("{scheme}://{safe_host}"),
    }
}

fn protocol_label(proto: HostProtocol) -> &'static str {
    match proto {
        HostProtocol::Native => "native",
        HostProtocol::Rdp => "rdp",
        HostProtocol::Vnc => "vnc",
        HostProtocol::Sandbox => "sandbox",
    }
}

fn provider_label(provider: ProviderId) -> &'static str {
    match provider {
        ProviderId::Anthropic => "anthropic",
        ProviderId::OpenAISub => "openai-sub",
        ProviderId::Gemini => "gemini",
        ProviderId::OpenAICompat => "openai-compat",
        ProviderId::LocalHarness => "local-harness",
        ProviderId::Ollama => "ollama",
    }
}

/// Builds a strictly sanitized Markdown diagnostics report from public/sanitized snapshots.
///
/// Guarantees:
/// - Never includes passwords, access tokens, API keys, API key previews, OAuth tokens, OAuth
///   emails/account IDs, bearer tokens, local file paths containing usernames, clipboard text or
///   images, screenshots, recorded action text, or playbook templates/parameters.
/// - When `opts.mask_hosts == true`, deterministically aliases all non-Sandbox host names and
///   addresses to `host-1`, `host-2`, … across both Saved Targets and Active Sessions.
pub fn build_diagnostics_bundle(
    env: &DiagnosticsEnvironment,
    config: &SanitizedConfig,
    hosts: &[HostPublicConfig],
    sessions: &[SessionInfo],
    playbooks: &[Playbook],
    opts: DiagnosticsOptions,
) -> DiagnosticsBundle {
    let now = Utc::now();
    let filename = format!("versyxdesk-diagnostics-{}.md", now.format("%Y%m%d-%H%M%S"));

    let mut host_alias: HashMap<&str, String> = HashMap::new();
    let mut alias_counter = 0usize;
    for h in hosts {
        if h.protocol == HostProtocol::Sandbox || h.id == "sandbox-win11" {
            continue;
        }
        alias_counter += 1;
        host_alias.insert(h.id.as_str(), format!("host-{alias_counter}"));
    }

    let connected_sessions = sessions.iter().filter(|s| s.connected).count();
    let active_provider = provider_label(config.agent.active_provider).to_string();

    let bind_display = if is_loopback_bind(&env.bind_host) {
        let clean = sanitize_md_cell(&env.bind_host, 64);
        format_http_host_port(&clean, env.server_port, false)
    } else if opts.mask_hosts {
        format!("[masked-non-loopback]:{}", env.server_port)
    } else {
        let clean = sanitize_md_cell(&env.bind_host, 64);
        format_http_host_port(&clean, env.server_port, false)
    };

    let mut md = String::with_capacity(2048);
    let _ = writeln!(md, "# VersyxDesk Diagnostics Bundle");
    let _ = writeln!(md);
    let _ = writeln!(
        md,
        "- **Generated (UTC):** {}",
        now.format("%Y-%m-%d %H:%M:%S UTC")
    );
    let _ = writeln!(
        md,
        "- **Redaction Mode:** {} (all secrets, tokens, emails, clipboard content, screenshots & playbook templates are always omitted)",
        if opts.mask_hosts {
            "Hostnames & IPs masked"
        } else {
            "Hostnames & IPs visible"
        }
    );
    let _ = writeln!(md);

    let _ = writeln!(md, "## Environment & Control Plane");
    let _ = writeln!(md);
    let _ = writeln!(md, "| Setting | Value |");
    let _ = writeln!(md, "| :--- | :--- |");
    let _ = writeln!(
        md,
        "| VersyxDesk Version | `v{}` |",
        sanitize_md_cell(&env.app_version, 32)
    );
    let _ = writeln!(md, "| Platform | `{}` |", sanitize_md_cell(&env.os_info, 48));
    let _ = writeln!(md, "| Bind Address | `{bind_display}` |");
    let _ = writeln!(
        md,
        "| Bearer Auth (`VERSYXDESK_API_TOKEN`) | {} |",
        if env.api_token_configured {
            "Enabled (token value redacted)"
        } else {
            "Disabled (loopback guard only)"
        }
    );
    let _ = writeln!(
        md,
        "| Custom Allowed Hosts (`VERSYXDESK_ALLOWED_HOSTS`) | {} |",
        if env.allowed_hosts_count == 0 {
            "None (loopback only)".to_string()
        } else {
            format!("{} entry(s) configured", env.allowed_hosts_count)
        }
    );
    let _ = writeln!(
        md,
        "| Local `ffmpeg` (MP4 DVR Export) | {} |",
        if env.ffmpeg_available {
            "Available"
        } else {
            "Not detected"
        }
    );
    let _ = writeln!(
        md,
        "| UI Preferences | sandbox={}, audio_muted={}, vol={}%, clip_sync={}, cursor_sync={}, grab_escape=`{}` |",
        config.ui.show_sandbox,
        config.ui.audio_muted,
        config.ui.audio_volume_percent,
        config.ui.clipboard_auto_sync,
        config.ui.remote_cursor_sync,
        config.ui.keyboard_grab_escape_chord.label(),
    );
    let _ = writeln!(md);

    let _ = writeln!(md, "## AI Providers & Agent Defaults");
    let _ = writeln!(md);
    let _ = writeln!(
        md,
        "- **Active Provider:** `{active_provider}` · **Autonomy:** `{:?}` · **Max Steps:** `{}` · **Grid Overlay:** `{}` · **UI Automation:** `{}`",
        config.agent.autonomy_mode,
        config.agent.max_steps,
        config.agent.grid_overlay_for_vision,
        config.agent.ui_automation_for_agent,
    );
    let _ = writeln!(
        md,
        "- **Anthropic:** key_configured=`{}`, model=`{}`, endpoint=`{}`",
        config.providers.anthropic.has_api_key,
        sanitize_md_cell(&config.providers.anthropic.model, 64),
        sanitize_url_for_diag(
            &config.providers.anthropic.base_url,
            "https://api.anthropic.com",
            opts.mask_hosts
        ),
    );
    let _ = writeln!(
        md,
        "- **OpenAI / ChatGPT Sub:** mode=`{:?}`, key_configured=`{}`, oauth_connected=`{}`, codex_cli_auth_found=`{}`, model=`{}`, endpoint=`{}`",
        config.providers.openai_sub.mode,
        config.providers.openai_sub.has_api_key,
        config.providers.openai_sub.oauth_connected,
        config.providers.openai_sub.codex_cli_auth_found,
        sanitize_md_cell(&config.providers.openai_sub.model, 64),
        sanitize_url_for_diag(
            &config.providers.openai_sub.base_url,
            "https://api.openai.com/v1",
            opts.mask_hosts
        ),
    );
    let _ = writeln!(
        md,
        "- **Google Gemini:** key_configured=`{}`, model=`{}`, endpoint=`{}`",
        config.providers.gemini.has_api_key,
        sanitize_md_cell(&config.providers.gemini.model, 64),
        sanitize_url_for_diag(
            &config.providers.gemini.base_url,
            "https://generativelanguage.googleapis.com",
            opts.mask_hosts
        ),
    );
    let _ = writeln!(
        md,
        "- **OpenAI-Compatible:** preset=`{}`, auth=`{:?}`, key_configured=`{}`, tools=`{}`, model=`{}`, endpoint=`{}`",
        sanitize_md_cell(&config.providers.openai_compat.preset, 32),
        config.providers.openai_compat.auth_style,
        config.providers.openai_compat.has_api_key,
        config.providers.openai_compat.supports_tools,
        sanitize_md_cell(&config.providers.openai_compat.model, 64),
        sanitize_url_for_diag(
            &config.providers.openai_compat.base_url,
            "https://openrouter.ai/api/v1",
            opts.mask_hosts
        ),
    );
    let _ = writeln!(
        md,
        "- **Local CLI Harness:** preset=`{:?}`, mode=`{:?}`, timeout_ms=`{}`",
        config.providers.local_harness.harness,
        config.providers.local_harness.mode,
        config.providers.local_harness.timeout_ms,
    );
    let _ = writeln!(
        md,
        "- **Ollama:** model=`{}`, num_ctx=`{}`, endpoint=`{}`",
        sanitize_md_cell(&config.providers.ollama.model, 64),
        config.providers.ollama.num_ctx,
        sanitize_url_for_diag(
            &config.providers.ollama.base_url,
            "http://127.0.0.1:11434",
            opts.mask_hosts
        ),
    );
    let _ = writeln!(md);

    let _ = writeln!(md, "## Saved Targets ({})", hosts.len());
    let _ = writeln!(md);
    if hosts.is_empty() {
        let _ = writeln!(md, "_No saved targets._");
    } else {
        let _ = writeln!(
            md,
            "| Target | Protocol | Address | TLS Pin | WoL | Regions | Guardrails |"
        );
        let _ = writeln!(md, "| :--- | :--- | :--- | :--- | :--- | ---: | :--- |");
        for h in hosts {
            let is_sb = h.protocol == HostProtocol::Sandbox || h.id == "sandbox-win11";
            let target_label = if opts.mask_hosts && !is_sb {
                host_alias
                    .get(h.id.as_str())
                    .cloned()
                    .unwrap_or_else(|| "host".into())
            } else {
                sanitize_md_cell(&h.name, 48)
            };
            let addr_label = if is_sb {
                "local-sandbox".to_string()
            } else if opts.mask_hosts {
                format!("[masked]:{}", h.port)
            } else {
                let clean_h = sanitize_md_cell(&h.hostname, 64);
                format_http_host_port(&clean_h, h.port, false)
            };
            let pin_label = if h.pinned_cert_sha256.is_some() {
                "pinned"
            } else {
                "none"
            };
            let wol_label = if h.mac_address.is_some() {
                if h.wol_broadcast.is_some() {
                    "mac + bcast"
                } else {
                    "mac"
                }
            } else {
                "none"
            };
            let regions_cnt = h.saved_regions.len();
            let zones_cnt = h.guardrails.protected_zones.len();
            let hotkeys_cnt = h.guardrails.blocked_hotkeys.len();
            let _ = writeln!(
                md,
                "| `{target_label}` | `{}` | `{addr_label}` | {pin_label} | {wol_label} | {regions_cnt} | {zones_cnt} zones / {hotkeys_cnt} hotkeys |",
                protocol_label(h.protocol),
            );
        }
    }
    let _ = writeln!(md);

    let _ = writeln!(
        md,
        "## Active Sessions ({} total, {} connected)",
        sessions.len(),
        connected_sessions
    );
    let _ = writeln!(md);
    if sessions.is_empty() {
        let _ = writeln!(md, "_No active sessions._");
    } else {
        let _ = writeln!(
            md,
            "| # | Target | Protocol | State | Host Ver | Display | Capabilities | Telemetry | Reconnect |"
        );
        let _ = writeln!(
            md,
            "| ---: | :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- |"
        );
        for (ix, s) in sessions.iter().enumerate() {
            let is_sb = s.protocol == HostProtocol::Sandbox || s.host_id == "sandbox-win11";
            let target_label = if opts.mask_hosts && !is_sb {
                host_alias
                    .get(s.host_id.as_str())
                    .cloned()
                    .unwrap_or_else(|| format!("session-host-{}", ix + 1))
            } else {
                sanitize_md_cell(&s.host_name, 48)
            };
            let state_label = if s.connected { "connected" } else { "disconnected" };
            let host_ver = s
                .host_version
                .as_deref()
                .map(|v| sanitize_md_cell(v, 24))
                .unwrap_or_else(|| "—".into());
            let disp = format!(
                "{}×{} ({} mon, {} sub)",
                s.width,
                s.height,
                s.remote_monitors.len().max(1),
                s.subscribed_monitors.len().max(1)
            );
            let mut caps: Vec<&str> = Vec::new();
            if s.audio_supported {
                caps.push(if s.audio_allowed { "audio" } else { "audio:off" });
            }
            if s.clipboard_image_supported {
                caps.push("imgclip");
            }
            if s.ui_automation_supported {
                caps.push(if s.ui_automation_allowed {
                    "uia"
                } else {
                    "uia:off"
                });
            }
            if s.remote_update_supported {
                caps.push(if s.remote_update_allowed {
                    "upd"
                } else {
                    "upd:off"
                });
            }
            if s.cursor_shape_supported {
                caps.push("cursor");
            }
            if s.multi_monitor_supported {
                caps.push("multimon");
            }
            if s.file_transfer_v2_supported {
                caps.push("ftv2");
            }
            if s.ssh_jump_via.is_some() {
                caps.push("ssh");
            }
            if let Some(transport) = s.active_transport {
                match transport {
                    crate::types::ActiveTransportKind::Quic => caps.push("quic"),
                    crate::types::ActiveTransportKind::Tcp => caps.push("tcp"),
                    crate::types::ActiveTransportKind::SshTcp => {
                        if !caps.contains(&"ssh") {
                            caps.push("ssh");
                        }
                    }
                }
            }
            if s.rdp_drive_enabled {
                caps.push(if s.rdp_drive_read_only {
                    "rdpdr:ro"
                } else {
                    "rdpdr"
                });
            }
            if s.power_actions_supported {
                caps.push(if s.power_actions_allowed {
                    "pwr"
                } else {
                    "pwr:off"
                });
            }
            if s.display_resize_supported {
                caps.push(if s.display_resize_allowed {
                    "resize"
                } else {
                    "resize:off"
                });
            }
            if s.privacy_curtain_supported {
                caps.push(if s.privacy_curtain_active {
                    "curtain:on"
                } else if s.privacy_curtain_allowed {
                    "curtain"
                } else {
                    "curtain:off"
                });
            }
            if s.video_codec_supported {
                if let Some(ref vc) = s.video_codec {
                    caps.push(vc.active_codec.badge_label(vc.hardware_accelerated));
                } else {
                    caps.push("video");
                }
            }
            if s.annotations_supported || s.support_chat_supported {
                caps.push(if s.annotations_allowed || s.support_chat_allowed {
                    "support"
                } else {
                    "support:off"
                });
            }
            let caps_str = if caps.is_empty() {
                "—".to_string()
            } else {
                caps.join(", ")
            };
            let telem_str = match s.telemetry.as_ref() {
                Some(t) => {
                    let rtt = t
                        .rtt_ms
                        .map(|ms| format!("{ms}ms"))
                        .unwrap_or_else(|| "—".into());
                    let kbps = (t.rx_bytes_per_sec.saturating_mul(8)) / 1000;
                    format!("{rtt} · {:.0}fps · {kbps}kbps", t.fps)
                }
                None => "—".into(),
            };
            let recon_str = match s.reconnect.as_ref() {
                Some(r) => format!("reconnecting ({}/{})", r.attempt, r.max_attempts),
                None => "idle".into(),
            };
            let _ = writeln!(
                md,
                "| {} | `{target_label}` | `{}` | {state_label} | `{host_ver}` | {disp} | {caps_str} | {telem_str} | {recon_str} |",
                ix + 1,
                protocol_label(s.protocol),
            );
        }
    }
    let _ = writeln!(md);

    let builtin_playbooks = playbooks.iter().filter(|p| p.builtin).count();
    let user_playbooks = playbooks.len().saturating_sub(builtin_playbooks);
    let host_scoped_playbooks = playbooks.iter().filter(|p| p.host_id.is_some()).count();
    let _ = writeln!(md, "## Playbooks Summary");
    let _ = writeln!(md);
    let _ = writeln!(
        md,
        "- **Total:** {} ({} built-in, {} user-saved, {} host-scoped) — prompt templates and parameter values omitted.",
        playbooks.len(),
        builtin_playbooks,
        user_playbooks,
        host_scoped_playbooks
    );

    let summary = DiagnosticsSummary {
        saved_hosts: hosts.len(),
        active_sessions: sessions.len(),
        connected_sessions,
        saved_playbooks: playbooks.len(),
        active_provider,
        api_token_configured: env.api_token_configured,
        ffmpeg_available: env.ffmpeg_available,
    };

    DiagnosticsBundle {
        filename,
        markdown: md,
        summary,
    }
}

/// Live local control-plane health + MCP discovery probe result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalMcpProbeResult {
    pub version: String,
    pub tools: usize,
    pub sse_enabled: bool,
}

/// Probes the local embedded HTTP/MCP server (`/api/health` and `/mcp`) using the bound host and
/// port without system proxies, without following redirects, and without ever returning or logging
/// `VERSYXDESK_API_TOKEN`.
pub async fn probe_local_mcp_engine(
    bind_host: &str,
    port: u16,
) -> Result<LocalMcpProbeResult, String> {
    let token = std::env::var("VERSYXDESK_API_TOKEN")
        .ok()
        .filter(|s| !s.is_empty());
    probe_local_mcp_engine_with_token(bind_host, port, token.as_deref()).await
}

/// Testable helper accepting an explicit optional bearer token without mutating process env vars.
pub async fn probe_local_mcp_engine_with_token(
    bind_host: &str,
    port: u16,
    api_token: Option<&str>,
) -> Result<LocalMcpProbeResult, String> {
    let base = format_local_http_base_url(bind_host, port);
    crate::ensure_rustls_crypto_provider();
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(3))
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| format!("HTTP client error: {}", e.without_url()))?;

    let health_url = format!("{base}/api/health");
    let health_resp = client
        .get(&health_url)
        .send()
        .await
        .map_err(|e| format!("Engine unreachable on :{port} ({})", e.without_url()))?;
    if !health_resp.status().is_success() {
        let code = health_resp.status();
        if code == reqwest::StatusCode::FORBIDDEN && !is_loopback_bind(bind_host) {
            return Err(
                "/api/health returned HTTP 403 (add bind host to VERSYXDESK_ALLOWED_HOSTS)".into(),
            );
        }
        return Err(format!("/api/health returned HTTP {code}"));
    }
    let health_json: serde_json::Value = health_resp
        .json()
        .await
        .map_err(|_| "Unexpected non-JSON /api/health response".to_string())?;
    if health_json["ok"].as_bool() != Some(true) {
        return Err("Endpoint on port is not a healthy VersyxDesk engine".into());
    }
    let version = health_json["version"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| "Missing version in /api/health response".to_string())?
        .to_string();

    let mcp_url = format!("{base}/mcp");
    let mut mcp_req = client.get(&mcp_url);
    if let Some(tok) = api_token
        && !tok.is_empty()
    {
        mcp_req = mcp_req.bearer_auth(tok);
    }
    let mcp_resp = mcp_req
        .send()
        .await
        .map_err(|e| format!("/mcp probe failed ({})", e.without_url()))?;
    if !mcp_resp.status().is_success() {
        return Err(format!("/mcp returned HTTP {}", mcp_resp.status()));
    }
    let mcp_json: serde_json::Value = mcp_resp
        .json()
        .await
        .map_err(|_| "Unexpected non-JSON /mcp response".to_string())?;
    if mcp_json["name"].as_str() != Some("versyxdesk") {
        return Err("Endpoint on /mcp is not VersyxDesk".into());
    }
    let tools = mcp_json["tools"]
        .as_u64()
        .ok_or_else(|| "Missing tool count in /mcp response".to_string())? as usize;
    let sse_enabled = mcp_json["resources"]["subscribe"]
        .as_bool()
        .unwrap_or(false);

    Ok(LocalMcpProbeResult {
        version,
        tools,
        sse_enabled,
    })
}

struct TempDiagGuard {
    path: Option<PathBuf>,
}

impl Drop for TempDiagGuard {
    fn drop(&mut self) {
        if let Some(p) = self.path.take() {
            let _ = std::fs::remove_file(p);
        }
    }
}

/// Validates `base_dir` BEFORE and AFTER creation against symlinks/NTFS junctions, sanitizes
/// `bundle.filename`, writes atomically to an owner-ACL-restricted temporary file, and commits
/// without overwriting any existing file (`name.md`, `name (1).md`, ...).
pub fn export_diagnostics_bundle_atomic(
    bundle: &DiagnosticsBundle,
    dest_dir_override: Option<&Path>,
) -> Result<PathBuf, String> {
    let clean_name = sanitize_native_filename(&bundle.filename)?;
    let base_dir = match dest_dir_override {
        Some(p) => p.to_path_buf(),
        None => dirs::download_dir().unwrap_or_else(|| CONFIG_STORE.get_data_dir()),
    };
    validate_dir_chain_no_disallowed_reparse(&base_dir)?;
    if let Ok(meta) = std::fs::symlink_metadata(&base_dir) {
        if meta.file_type().is_symlink() || !meta.is_dir() {
            return Err("Diagnostics export directory is a symlink or not a directory.".into());
        }
    } else {
        std::fs::create_dir_all(&base_dir)
            .map_err(|e| format!("Failed creating diagnostics export directory: {e}"))?;
        validate_dir_chain_no_disallowed_reparse(&base_dir)?;
    }

    let tmp_path = base_dir.join(format!(
        ".vxd-diag-{}.tmp",
        uuid::Uuid::new_v4().simple()
    ));
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp_path)
        .map_err(|e| format!("Failed creating temporary diagnostics file: {e}"))?;
    let mut guard = TempDiagGuard {
        path: Some(tmp_path.clone()),
    };
    f.write_all(bundle.markdown.as_bytes())
        .map_err(|e| format!("Failed writing diagnostics bundle: {e}"))?;
    f.sync_all()
        .map_err(|e| format!("Failed syncing diagnostics bundle: {e}"))?;
    drop(f);
    // Apply owner-only ACL BEFORE committing the file into its final filename.
    restrict_path_to_owner(&tmp_path)
        .map_err(|e| format!("Failed restricting diagnostics file permissions: {e}"))?;

    let final_path = commit_part_file_collision_safe(&tmp_path, &base_dir, &clean_name)?;
    guard.path = None;
    Ok(final_path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{
        AgentDefaultsConfig, AutonomyMode, ControlMode, HarnessMode, HarnessPreset,
        HostGuardrails, LocalHarnessProviderConfig, McpApprovalMode, MonitorPreset,
        OllamaProviderConfig, OpenAICompatAuthStyle, OpenAISubMode, PlaybookKind, PlaybookParam,
        ProtectedZone, SanitizedAnthropicConfig, SanitizedGeminiConfig,
        SanitizedOpenAICompatConfig, SanitizedOpenAISubConfig, SanitizedProvidersConfig,
        SavedRegion, UiPreferences, UpdatePreferences,
    };

    fn sample_sanitized_config() -> SanitizedConfig {
        SanitizedConfig {
            agent: AgentDefaultsConfig {
                active_provider: ProviderId::Anthropic,
                autonomy_mode: AutonomyMode::Confirm,
                max_steps: 25,
                step_delay_ms: 400,
                grid_overlay_for_vision: true,
                screenshot_max_width: 1280,
                ui_automation_for_agent: true,
                max_agents_per_session: 4,
            },
            providers: SanitizedProvidersConfig {
                anthropic: SanitizedAnthropicConfig {
                    has_api_key: true,
                    api_key_preview: "sk-ant-SECRET-PREVIEW-9999".into(),
                    base_url: "https://user:supersecret@internal-proxy.corp.local/v1?api_key=LEAK"
                        .into(),
                    model: "claude-sonnet-4-5".into(),
                    max_tokens: 4096,
                    thinking_budget: Some(2048),
                },
                openai_sub: SanitizedOpenAISubConfig {
                    mode: OpenAISubMode::Subscription,
                    model: "gpt-5".into(),
                    has_api_key: true,
                    api_key_preview: "sk-proj-OPENAI-PREVIEW-8888".into(),
                    base_url: "https://api.openai.com/v1".into(),
                    codex_base_url: "https://chatgpt.com/backend-api".into(),
                    oauth_connected: true,
                    oauth_account_id: Some("acct_SECRET_OAUTH_ID".into()),
                    oauth_email: Some("private.ceo@secret-corp.example".into()),
                    oauth_plan_type: Some("pro".into()),
                    oauth_expires_at: Some(1_900_000_000),
                    oauth_source: Some("oauth".into()),
                    codex_cli_auth_found: true,
                    codex_cli_auth_path: r"C:\Users\SecretUsername\.codex\auth.json".into(),
                    codex_cli_email: Some("codex.private@secret-corp.example".into()),
                    codex_cli_plan_type: Some("pro".into()),
                },
                gemini: SanitizedGeminiConfig {
                    has_api_key: true,
                    api_key_preview: "AIzaSy-SECRET-PREVIEW-7777".into(),
                    base_url: "https://generativelanguage.googleapis.com".into(),
                    model: "gemini-2.5-flash".into(),
                    max_tokens: 4096,
                    thinking_budget: None,
                },
                openai_compat: SanitizedOpenAICompatConfig {
                    preset: "openrouter".into(),
                    has_api_key: true,
                    api_key_preview: "sk-or-SECRET-PREVIEW-6666".into(),
                    auth_style: OpenAICompatAuthStyle::Bearer,
                    base_url: "https://internal-litellm.corp.local/v1".into(),
                    model: "google/gemini-2.5-flash".into(),
                    api_version: None,
                    max_tokens: 2048,
                    supports_tools: true,
                },
                local_harness: LocalHarnessProviderConfig {
                    harness: HarnessPreset::Claude,
                    binary_path: r"C:\Users\SecretUsername\bin\claude.exe".into(),
                    mode: HarnessMode::Mcp,
                    model: String::new(),
                    extra_args: "--api-key SUPER_SECRET_ARG".into(),
                    custom_command_template: "mycmd --token SECRET_CMD_TOK".into(),
                    timeout_ms: 180_000,
                },
                ollama: OllamaProviderConfig {
                    base_url: "http://198.51.100.42:11434".into(),
                    model: "qwen2.5vl:7b".into(),
                    num_ctx: 8192,
                    keep_alive: "5m".into(),
                },
            },
            updates: UpdatePreferences::default(),
            ui: UiPreferences::default(),
            key_deck: Vec::new(),
            companion_bridge: Default::default(),
        }
    }

    fn sample_hosts() -> Vec<HostPublicConfig> {
        vec![
            HostPublicConfig {
                id: "sandbox-win11".into(),
                name: "Windows 11 Sandbox".into(),
                description: Some("Local test sandbox".into()),
                protocol: HostProtocol::Sandbox,
                hostname: "sandbox.local".into(),
                port: 3389,
                username: None,
                has_password: false,
                domain: None,
                security: None,
                ignore_cert: Some(true),
                pinned_cert_sha256: None,
                mac_address: None,
                wol_broadcast: None,
                width: Some(1280),
                height: Some(720),
                dpi: Some(96),
                resize_method: None,
                monitor_preset: None,
                enable_wallpaper: None,
                enable_font_smoothing: None,
                enable_desktop_composition: None,
                enable_audio: None,
                color_depth: None,
                saved_regions: Vec::new(),
                guardrails: HostGuardrails::default(),
                key_deck: Vec::new(),
                ssh_tunnel: None,
                transport_mode: Some(crate::types::NativeTransportMode::Quic),
                rdp_monitor_layout: None,
                rdp_drive_redirection: Some(true),
                rdp_shared_dir: Some(r"C:\Users\SecretRdpUser\PrivateShare".into()),
                rdp_drive_read_only: Some(true),
                tags: None,
                created_at: String::new(),
                updated_at: String::new(),
            },
            HostPublicConfig {
                id: "host-corp".into(),
                name: "FINANCE-WORKSTATION-01".into(),
                description: Some("Contains sensitive description notes".into()),
                protocol: HostProtocol::Native,
                hostname: "198.51.100.77".into(),
                port: 4685,
                username: Some("corp_admin_secret".into()),
                has_password: true,
                domain: Some("CORP-SECRET-DOM".into()),
                security: None,
                ignore_cert: Some(true),
                pinned_cert_sha256: Some("ab".repeat(32)),
                mac_address: Some("02:AA:BB:CC:DD:EE".into()),
                wol_broadcast: Some("198.51.100.255".into()),
                width: Some(1920),
                height: Some(1080),
                dpi: Some(96),
                resize_method: None,
                monitor_preset: None,
                enable_wallpaper: None,
                enable_font_smoothing: None,
                enable_desktop_composition: None,
                enable_audio: Some(true),
                color_depth: None,
                saved_regions: vec![SavedRegion {
                    name: "vault_input".into(),
                    description: None,
                    x: 10,
                    y: 20,
                    width: 300,
                    height: 100,
                }],
                guardrails: HostGuardrails {
                    blocked_hotkeys: vec!["win+l".into()],
                    protected_zones: vec![ProtectedZone {
                        name: "Delete DB".into(),
                        x: 0,
                        y: 0,
                        width: 100,
                        height: 40,
                    }],
                },
                key_deck: Vec::new(),
                ssh_tunnel: None,
                transport_mode: Some(crate::types::NativeTransportMode::Quic),
                rdp_monitor_layout: None,
                rdp_drive_redirection: Some(true),
                rdp_shared_dir: Some(r"C:\Users\SecretRdpUser\PrivateShare".into()),
                rdp_drive_read_only: Some(true),
                tags: None,
                created_at: String::new(),
                updated_at: String::new(),
            },
        ]
    }

    fn sample_sessions() -> Vec<SessionInfo> {
        vec![SessionInfo {
            id: "sess-1".into(),
            host_id: "host-corp".into(),
            host_name: "FINANCE-WORKSTATION-01".into(),
            host_version: Some("0.1.16".into()),
            protocol: HostProtocol::Native,
            width: 1920,
            height: 1080,
            connected: true,
            browser_attached: false,
            headless_ready: true,
            control_mode: ControlMode::Human,
            mcp_approval_mode: McpApprovalMode::Auto,
            monitor_preset: MonitorPreset::Primary,
            created_at: String::new(),
            last_activity_at: String::new(),
            clipboard_text: "TOP-SECRET-CLIPBOARD-PASSWORD-12345".into(),
            recorded_action_count: 5,
            timeline_count: 10,
            remote_monitors: Vec::new(),
            active_monitor_index: 0,
            audio_supported: true,
            audio_allowed: true,
            audio_active: false,
            audio_streaming: false,
            audio_status_message: None,
            clipboard_image_supported: true,
            clipboard_image: None,
            telemetry_supported: true,
            telemetry: None,
            ui_automation_supported: true,
            ui_automation_allowed: true,
            window_control_supported: false,
            relative_mouse_supported: false,
            pen_input_supported: false,
            precision_gesture_supported: false,
            remote_update_supported: true,
            remote_update_allowed: false,
            host_install_mode: None,
            cursor_shape_supported: true,
            multi_monitor_supported: true,
            subscribed_monitors: vec![0],
            file_transfer_v2_supported: true,
            max_chunked_file_bytes: 2 * 1024 * 1024 * 1024,
            power_actions_supported: true,
            power_actions_allowed: false,
            host_mac_address: Some("02:AA:BB:CC:DD:EE".into()),
            display_resize_supported: false,
            display_resize_allowed: false,
            headless_display: None,
            display_mode_modified: false,
            privacy_curtain_supported: false,
            privacy_curtain_allowed: false,
            privacy_curtain_active: false,
            privacy_curtain_local_input_locked: false,
            approval_pending: None,
            video_codec_supported: false,
            video_codec: None,
            video_decoder_diag: None,
            token_label: None,
            token_role: None,
            token_expires_at: None,
            input_allowed: true,
            clipboard_allowed: true,
            files_allowed: true,
            ssh_jump_via: None,
            video_recording: None,
            annotations_supported: false,
            annotations_allowed: false,
            annotations_active: false,
            annotations_captured_in_video: false,
            support_chat_supported: false,
            support_chat_allowed: false,
            support_chat_count: 0,
            support_chat_last_id: 0,
            remote_shell_supported: false,
            remote_shell_allowed: false,
            file_browser_supported: false,
            file_browser_allowed: false,
            active_transport: Some(crate::types::ActiveTransportKind::Quic),
            rdp_drive_enabled: true,
            rdp_drive_read_only: true,
            rdp_shared_dir: Some(r"C:\Users\SecretRdpUser\LiveShare".into()),
            remote_update: None,
            reconnect: None,
        }]
    }

    fn sample_playbooks() -> Vec<Playbook> {
        vec![Playbook {
            id: "pb-secret".into(),
            name: "Deploy Prod".into(),
            description: None,
            host_id: Some("host-corp".into()),
            tags: vec![],
            params: vec![PlaybookParam {
                name: "db_pass".into(),
                label: None,
                description: None,
                default_value: Some("SHOULD_NEVER_APPEAR_IN_DIAG".into()),
                required: true,
                secret: true,
            }],
            kind: PlaybookKind::Prompt {
                prompt: "Login with SECRET_TEMPLATE_TEXT and deploy".into(),
                autonomy_mode: None,
                max_steps: None,
            },
            builtin: false,
            created_at: String::new(),
            updated_at: String::new(),
        }]
    }

    #[test]
    fn diagnostics_bundle_redacts_all_secrets_pii_and_masked_hosts() {
        let env = DiagnosticsEnvironment {
            app_version: "0.1.16".into(),
            os_info: "windows (x86_64)".into(),
            bind_host: "198.51.100.10".into(),
            server_port: 4695,
            api_token_configured: true,
            allowed_hosts_count: 2,
            ffmpeg_available: true,
        };
        let cfg = sample_sanitized_config();
        let hosts = sample_hosts();
        let sessions = sample_sessions();
        let playbooks = sample_playbooks();

        let masked = build_diagnostics_bundle(
            &env,
            &cfg,
            &hosts,
            &sessions,
            &playbooks,
            DiagnosticsOptions { mask_hosts: true },
        );
        for (idx, forbidden) in [
            "sk-ant-SECRET",
            "sk-proj-OPENAI",
            "AIzaSy-SECRET-PREVIEW-7777",
            "sk-or-SECRET-PREVIEW-6666",
            "supersecret",
            "api_key=LEAK",
            "acct_SECRET_OAUTH_ID",
            "private.ceo@secret-corp.example",
            "codex.private@secret-corp.example",
            "SecretUsername",
            "SUPER_SECRET_ARG",
            "SECRET_CMD_TOK",
            "TOP-SECRET-CLIPBOARD-PASSWORD-12345",
            "SHOULD_NEVER_APPEAR_IN_DIAG",
            "SECRET_TEMPLATE_TEXT",
            "corp_admin_secret",
            "CORP-SECRET-DOM",
            "sensitive description notes",
            "02:AA:BB:CC:DD:EE",
            "abababababab",
            "FINANCE-WORKSTATION-01",
            "198.51.100.77",
            "198.51.100.10",
            "198.51.100.42",
            "internal-proxy.corp.local",
            "internal-litellm.corp.local",
            "SecretRdpUser",
            "PrivateShare",
            "LiveShare",
        ]
        .into_iter()
        .enumerate()
        {
            assert!(
                !masked.markdown.contains(forbidden),
                "masked diagnostics leaked forbidden test vector #{idx}"
            );
        }
        assert!(masked.markdown.contains("`host-1`"));
        assert!(masked.markdown.contains("[masked]:4685"));
        assert!(masked.markdown.contains("Enabled (token value redacted)"));
        assert!(masked.markdown.contains("quic"));
        assert!(masked.markdown.contains("rdpdr:ro"));
        assert_eq!(masked.summary.saved_hosts, 2);
        assert_eq!(masked.summary.connected_sessions, 1);

        let unmasked = build_diagnostics_bundle(
            &env,
            &cfg,
            &hosts,
            &sessions,
            &playbooks,
            DiagnosticsOptions { mask_hosts: false },
        );
        assert!(unmasked.markdown.contains("FINANCE-WORKSTATION-01"));
        assert!(unmasked.markdown.contains("198.51.100.77:4685"));
        assert!(unmasked.markdown.contains("quic"));
        assert!(unmasked.markdown.contains("rdpdr:ro"));
        for (idx, still_forbidden) in [
            "sk-ant-SECRET",
            "sk-proj-OPENAI",
            "AIzaSy-SECRET-PREVIEW-7777",
            "sk-or-SECRET-PREVIEW-6666",
            "supersecret",
            "api_key=LEAK",
            "acct_SECRET_OAUTH_ID",
            "private.ceo@secret-corp.example",
            "codex.private@secret-corp.example",
            "SecretUsername",
            "SUPER_SECRET_ARG",
            "SECRET_CMD_TOK",
            "TOP-SECRET-CLIPBOARD-PASSWORD-12345",
            "SHOULD_NEVER_APPEAR_IN_DIAG",
            "SECRET_TEMPLATE_TEXT",
            "corp_admin_secret",
            "02:AA:BB:CC:DD:EE",
            "SecretRdpUser",
            "PrivateShare",
            "LiveShare",
        ]
        .into_iter()
        .enumerate()
        {
            assert!(
                !unmasked.markdown.contains(still_forbidden),
                "unmasked diagnostics leaked forbidden test vector #{idx}"
            );
        }
    }

    #[test]
    fn sanitize_url_and_markdown_cell_block_schemeless_leaks_and_injection() {
        // Schemeless URL with credentials/query/Markdown must NEVER leak in either mode!
        let schemeless = "user:PASS@internal.corp.local/v1?key=SECRET|`bad`";
        assert_eq!(
            sanitize_url_for_diag(schemeless, "https://api.openai.com/v1", true),
            "custom ([masked])"
        );
        assert_eq!(
            sanitize_url_for_diag(schemeless, "https://api.openai.com/v1", false),
            "custom ([masked])"
        );
        // Non-http(s) schemes are masked completely
        assert_eq!(
            sanitize_url_for_diag("file:///C:/Users/Secret/key.txt", "https://api.openai.com/v1", false),
            "custom ([masked])"
        );
        // Valid credentialed HTTPS URL strips userinfo, path, query, and fragment
        assert_eq!(
            sanitize_url_for_diag(
                "https://admin:hunter2@proxy.example:8443/api?token=abc#frag",
                "https://api.openai.com/v1",
                false
            ),
            "https://proxy.example:8443"
        );
        assert_eq!(
            sanitize_url_for_diag(
                "https://admin:hunter2@proxy.example:8443/api?token=abc#frag",
                "https://api.openai.com/v1",
                true
            ),
            "custom (https://[masked])"
        );

        // Markdown cell sanitization blocks GFM table breaks (`|`, `\|`), backticks, newlines,
        // Unicode line separators, and BiDi overrides.
        let nasty = "host\\|col2|col3`code`\r\n\u{2028}\u{202E}spoof\u{2066}";
        let clean = sanitize_md_cell(nasty, 64);
        assert!(!clean.contains('|'));
        assert!(!clean.contains('`'));
        assert!(!clean.contains('\n'));
        assert!(!clean.contains('\r'));
        assert!(!clean.contains('\u{2028}'));
        assert!(!clean.contains('\u{202E}'));
        assert!(!clean.contains('\u{2066}'));

        // IPv6 and wildcard formatting
        assert_eq!(format_http_host_port("0.0.0.0", 4680, true), "127.0.0.1:4680");
        assert_eq!(format_http_host_port("::", 4680, true), "[::1]:4680");
        assert_eq!(format_http_host_port("::1", 4680, false), "[::1]:4680");
        assert_eq!(format_http_host_port("[::1]", 4680, false), "[::1]:4680");
    }

    #[test]
    fn mcp_setup_snippets_are_valid_powershell_and_json_for_ipv4_and_ipv6() {
        for client in McpClientKind::ALL {
            let open = render_mcp_setup_snippet(client, "127.0.0.1", 4691, false);
            assert!(open.contains("http://127.0.0.1:4691/mcp"));
            assert!(!open.contains("Authorization"));

            let authed = render_mcp_setup_snippet(client, "::1", 4691, true);
            assert!(authed.contains("http://[::1]:4691/mcp"));
            assert!(authed.contains("Bearer <YOUR_VERSYXDESK_API_TOKEN>"));

            match client {
                McpClientKind::ClaudeCode => {
                    // Single-line command (no POSIX `\` continuation breaking PowerShell/cmd.exe)
                    assert!(!authed.contains('\n'));
                    assert!(!authed.contains('\\'));
                }
                McpClientKind::Cursor | McpClientKind::Antigravity => {
                    let parsed_open: serde_json::Value =
                        serde_json::from_str(&open).expect("valid open JSON snippet");
                    let parsed_auth: serde_json::Value =
                        serde_json::from_str(&authed).expect("valid auth JSON snippet");
                    assert!(parsed_open["mcpServers"]["versyxdesk"].is_object());
                    assert_eq!(
                        parsed_auth["mcpServers"]["versyxdesk"]["headers"]["Authorization"],
                        "Bearer <YOUR_VERSYXDESK_API_TOKEN>"
                    );
                }
                McpClientKind::OpenAiCodex => {
                    assert!(authed.contains("[mcp_servers.versyxdesk]"));
                }
            }
        }
    }

    #[test]
    fn export_diagnostics_bundle_writes_atomically_rejects_traversal_and_junctions() {
        let tmp_dir = std::env::temp_dir().join(format!(
            "versyxdesk-diag-export-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp_dir);
        std::fs::create_dir_all(&tmp_dir).unwrap();

        let make_bundle = |filename: &str| DiagnosticsBundle {
            filename: filename.into(),
            markdown: "# Test Diagnostics\n".into(),
            summary: DiagnosticsSummary {
                saved_hosts: 0,
                active_sessions: 0,
                connected_sessions: 0,
                saved_playbooks: 0,
                active_provider: "anthropic".into(),
                api_token_configured: false,
                ffmpeg_available: false,
            },
        };

        // 1. Atomic collision-safe commit
        let b = make_bundle("versyxdesk-diagnostics-20261222-000000.md");
        let p1 = export_diagnostics_bundle_atomic(&b, Some(&tmp_dir)).unwrap();
        let p2 = export_diagnostics_bundle_atomic(&b, Some(&tmp_dir)).unwrap();
        assert_ne!(p1, p2);
        assert!(p2.file_name().unwrap().to_string_lossy().contains("(1).md"));
        assert_eq!(std::fs::read_to_string(&p1).unwrap(), "# Test Diagnostics\n");
        assert_eq!(std::fs::read_to_string(&p2).unwrap(), "# Test Diagnostics\n");

        // 2. Path traversal filename MUST be rejected
        assert!(
            export_diagnostics_bundle_atomic(&make_bundle("..\\escape.md"), Some(&tmp_dir))
                .is_err()
        );
        assert!(
            export_diagnostics_bundle_atomic(&make_bundle("sub/escape.md"), Some(&tmp_dir))
                .is_err()
        );

        // 3. NTFS junction destination directory MUST be rejected before writing
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            let secret_dir = tmp_dir.join("secret_target");
            let junc_dir = tmp_dir.join("diag_junction");
            std::fs::create_dir_all(&secret_dir).unwrap();
            let status = std::process::Command::new("cmd.exe")
                .args([
                    "/C",
                    "mklink",
                    "/J",
                    &junc_dir.to_string_lossy(),
                    &secret_dir.to_string_lossy(),
                ])
                .creation_flags(0x0800_0000)
                .status()
                .expect("mklink /J");
            assert!(status.success());
            assert!(export_diagnostics_bundle_atomic(&b, Some(&junc_dir)).is_err());
            assert!(std::fs::read_dir(&secret_dir).unwrap().next().is_none());
            let _ = std::fs::remove_dir(&junc_dir);
        }

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }
}
