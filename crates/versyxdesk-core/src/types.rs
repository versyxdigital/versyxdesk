pub use crate::store::vault::{
    VaultConfig, VaultKdfParams, VaultLockMode, VaultPublicStatus, WindowsHelloAvailability,
};
pub use crate::desktop::discovery::{DiscoveredHost, DiscoverySource, PairingUri};
pub use crate::desktop::hdr::HdrToneMapOperator;
pub use crate::desktop::native_proto::{
    ActiveVideoCodec, AnnotationEventPayload, AnnotationPoint, AnnotationStatusPayload,
    AuthPendingPayload, DisplayModeEntry, DisplayModeErrorCode, DisplayModeOp,
    DisplayModeRequestPayload, DisplayModeResponsePayload, FileBrowserOp,
    FileBrowserRequestPayload, FileBrowserResponsePayload, HeadlessDisplayStatus, HostInstallMode,
    HostUpdatePhase, HostUpdateRequestPayload, HostUpdateStatusPayload, NativePenEvent,
    NativePinchGestureEvent, NativeVideoFrame, PenPhase, PinchPhase, PrivacyCurtainRequestPayload,
    PrivacyCurtainStatusPayload, RemoteBrowseEntry, RemoteBrowseRoot, RemoteBrowseRootKind,
    RemoteShellKind, RemoteWalkFileEntry, ShellControlPayload, ShellEventPayload, ShellIoPayload,
    SupportChatEventPayload, SupportChatMessagePayload, SupportChatSender, TokenPermissions,
    TokenRole, VideoCodecConfigPayload, VideoCodecMode, VideoCodecStatusPayload,
};
pub use crate::desktop::ui_tree::{
    OcrFallbackMode, OcrLine, OcrWord, ResolvedUiTarget, UiElementNode, UiElementSelector,
    UiInspectOptions, UiInspectResult, UiInspectScope, UiRect, UiTextMatchMode,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HostProtocol {
    Native,
    Rdp,
    Vnc,
    Sandbox,
}

/// Transport mode preference for Versyx Native v2 hosts (`Auto` tries QUIC UDP first with fast
/// staggered TCP fallback; `Quic` enforces UDP + TLS 1.3 only; `Tcp` forces TLS 1.3 over TCP).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NativeTransportMode {
    #[default]
    Auto,
    Quic,
    Tcp,
}

impl NativeTransportMode {
    pub const ALL: [Self; 3] = [Self::Auto, Self::Quic, Self::Tcp];

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto (QUIC + TCP)",
            Self::Quic => "QUIC (UDP)",
            Self::Tcp => "TCP Only",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Quic => "QUIC",
            Self::Tcp => "TCP",
        }
    }
}

/// Active negotiated transport layer reported on live sessions (`SessionInfo.active_transport`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActiveTransportKind {
    Tcp,
    Quic,
    SshTcp,
}

impl ActiveTransportKind {
    pub fn badge(self) -> &'static str {
        match self {
            Self::Tcp => "TCP",
            Self::Quic => "QUIC",
            Self::SshTcp => "SSH",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Tcp => "TLS 1.3 · TCP",
            Self::Quic => "TLS 1.3 · QUIC (UDP)",
            Self::SshTcp => "SSH Tunnel · TCP",
        }
    }
}

/// Multi-monitor layout preset advertised to Direct RDP servers (`ClientMonitorData` / `MS-RDPEDISP`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RdpMonitorLayoutPreset {
    #[default]
    Single,
    MatchLocal,
    Dual1080p,
    Dual1440p,
}

impl RdpMonitorLayoutPreset {
    pub const ALL: [Self; 4] = [
        Self::Single,
        Self::MatchLocal,
        Self::Dual1080p,
        Self::Dual1440p,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Single => "Single Monitor",
            Self::MatchLocal => "Match Local Displays",
            Self::Dual1080p => "Dual 1920×1080",
            Self::Dual1440p => "Dual 2560×1440",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Single => "Single",
            Self::MatchLocal => "Match Local",
            Self::Dual1080p => "Dual 1080p",
            Self::Dual1440p => "Dual 1440p",
        }
    }
}

/// Sanitized single-line activity entry emitted when a remote RDP server accesses the redirected
/// `\\tsclient\VersyxDesk` (`RDPDR`) folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RdpDriveActivityEntry {
    pub action: String,
    pub path: String,
    #[serde(default)]
    pub bytes: u64,
    pub timestamp_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MonitorInfo {
    pub index: u32,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub x: i32,
    pub y: i32,
    pub primary: bool,
    #[serde(default)]
    pub hdr: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RdpSecurity {
    Any,
    Nla,
    Tls,
    Rdp,
    Vmconnect,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MonitorPreset {
    #[serde(rename = "primary")]
    Primary,
    #[serde(rename = "all")]
    All,
    #[serde(rename = "monitor-1")]
    Monitor1,
    #[serde(rename = "monitor-2")]
    Monitor2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ResizeMethod {
    DisplayUpdate,
    Reconnect,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyDeckEntry {
    #[serde(default)]
    pub id: String,
    pub label: String,
    pub keys: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedRegion {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProtectedZone {
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostGuardrails {
    #[serde(default)]
    pub blocked_hotkeys: Vec<String>,
    #[serde(default)]
    pub protected_zones: Vec<ProtectedZone>,
}

impl Default for HostGuardrails {
    fn default() -> Self {
        Self {
            blocked_hotkeys: vec!["win+l".to_string()],
            protected_zones: vec![],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SshAuthMethod {
    #[default]
    PrivateKey,
    Password,
}

fn default_ssh_port() -> u16 {
    22
}

fn default_ssh_use_known_hosts() -> bool {
    true
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SshTunnelConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub jump_host: String,
    #[serde(default = "default_ssh_port")]
    pub jump_port: u16,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub auth_method: SshAuthMethod,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub private_key_path: Option<String>,
    /// Optional in-memory PEM/OpenSSH private key (primarily for mobile Keychain/Keystore where
    /// filesystem `~/.ssh/` paths do not exist). Sealed at rest in Vault and masked in public views.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub private_key_pem: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_passphrase: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned_host_key_sha256: Option<String>,
    #[serde(default = "default_ssh_use_known_hosts")]
    pub use_known_hosts: bool,
}

impl std::fmt::Debug for SshTunnelConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SshTunnelConfig")
            .field("enabled", &self.enabled)
            .field("jump_host", &self.jump_host)
            .field("jump_port", &self.jump_port)
            .field("username", &self.username)
            .field("auth_method", &self.auth_method)
            .field("private_key_path", &self.private_key_path)
            .field(
                "private_key_pem",
                &self.private_key_pem.as_ref().map(|_| "[REDACTED]"),
            )
            .field(
                "key_passphrase",
                &self.key_passphrase.as_ref().map(|_| "[REDACTED]"),
            )
            .field("password", &self.password.as_ref().map(|_| "[REDACTED]"))
            .field("pinned_host_key_sha256", &self.pinned_host_key_sha256)
            .field("use_known_hosts", &self.use_known_hosts)
            .finish()
    }
}

impl Default for SshTunnelConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            jump_host: String::new(),
            jump_port: 22,
            username: String::new(),
            auth_method: SshAuthMethod::PrivateKey,
            private_key_path: None,
            private_key_pem: None,
            key_passphrase: None,
            password: None,
            pinned_host_key_sha256: None,
            use_known_hosts: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SshTunnelPublicConfig {
    pub enabled: bool,
    pub jump_host: String,
    pub jump_port: u16,
    pub username: String,
    pub auth_method: SshAuthMethod,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub private_key_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pinned_host_key_sha256: Option<String>,
    pub use_known_hosts: bool,
    pub has_password: bool,
    pub has_key_passphrase: bool,
    #[serde(default)]
    pub has_private_key_pem: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostConfig {
    pub id: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub protocol: HostProtocol,
    pub hostname: String,
    pub port: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub domain: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub security: Option<RdpSecurity>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ignore_cert: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned_cert_sha256: Option<String>,
    /// Optional canonical MAC address (`AA:BB:CC:DD:EE:FF`) for Wake-on-LAN Magic Packets.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mac_address: Option<String>,
    /// Optional IPv4 broadcast override for Wake-on-LAN (e.g. `192.0.2.255`; auto LAN when unset).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wol_broadcast: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dpi: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resize_method: Option<ResizeMethod>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub monitor_preset: Option<MonitorPreset>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enable_wallpaper: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enable_font_smoothing: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enable_desktop_composition: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enable_audio: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color_depth: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub saved_regions: Option<Vec<SavedRegion>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub guardrails: Option<HostGuardrails>,
    /// Optional per-host custom Windows Key Deck shortcuts (displayed alongside the global Key Deck).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_deck: Option<Vec<KeyDeckEntry>>,
    /// Optional pure-Rust SSH jump-host / bastion tunnel (`direct-tcpip`) wrapping this host's transport.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh_tunnel: Option<SshTunnelConfig>,
    /// Versyx Native transport preference (`Auto` = QUIC UDP + TCP fallback, `Quic`, or `Tcp`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transport_mode: Option<NativeTransportMode>,
    /// Direct RDP multi-monitor layout preset (`Single`, `MatchLocal`, `Dual1080p`, `Dual1440p`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rdp_monitor_layout: Option<RdpMonitorLayoutPreset>,
    /// Opt-in Direct RDP drive redirection (`RDPDR`, mounts local folder as `\\tsclient\VersyxDesk`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rdp_drive_redirection: Option<bool>,
    /// Optional local directory override for Direct RDP `RDPDR` drive redirection.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rdp_shared_dir: Option<String>,
    /// When `true`, mounts the Direct RDP `RDPDR` redirected drive strictly read-only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rdp_drive_read_only: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<String>>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostPublicConfig {
    pub id: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub protocol: HostProtocol,
    pub hostname: String,
    pub port: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub domain: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub security: Option<RdpSecurity>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ignore_cert: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned_cert_sha256: Option<String>,
    /// Optional canonical MAC address (`AA:BB:CC:DD:EE:FF`) for Wake-on-LAN Magic Packets.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mac_address: Option<String>,
    /// Optional IPv4 broadcast override for Wake-on-LAN (e.g. `192.0.2.255`; auto LAN when unset).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wol_broadcast: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dpi: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resize_method: Option<ResizeMethod>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub monitor_preset: Option<MonitorPreset>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enable_wallpaper: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enable_font_smoothing: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enable_desktop_composition: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enable_audio: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color_depth: Option<u8>,
    pub saved_regions: Vec<SavedRegion>,
    pub guardrails: HostGuardrails,
    /// Per-host custom Windows Key Deck shortcuts.
    #[serde(default)]
    pub key_deck: Vec<KeyDeckEntry>,
    /// Optional sanitized SSH jump-host / bastion tunnel configuration (secrets masked).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh_tunnel: Option<SshTunnelPublicConfig>,
    /// Versyx Native transport preference (`Auto`, `Quic`, or `Tcp`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transport_mode: Option<NativeTransportMode>,
    /// Direct RDP multi-monitor layout preset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rdp_monitor_layout: Option<RdpMonitorLayoutPreset>,
    /// Opt-in Direct RDP drive redirection (`RDPDR`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rdp_drive_redirection: Option<bool>,
    /// Optional local directory override for Direct RDP `RDPDR` drive redirection (redacted on MCP).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rdp_shared_dir: Option<String>,
    /// Read-only flag for Direct RDP `RDPDR` drive redirection.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rdp_drive_read_only: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<String>>,
    pub created_at: String,
    pub updated_at: String,
    pub has_password: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProviderId {
    #[serde(rename = "anthropic")]
    Anthropic,
    #[serde(rename = "openai-sub")]
    OpenAISub,
    #[serde(rename = "gemini")]
    Gemini,
    #[serde(rename = "openai-compat")]
    OpenAICompat,
    #[serde(rename = "local-harness")]
    LocalHarness,
    #[serde(rename = "ollama")]
    Ollama,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnthropicProviderConfig {
    pub api_key: String,
    pub base_url: String,
    pub model: String,
    pub max_tokens: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thinking_budget: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OpenAISubMode {
    Subscription,
    ApiKey,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenAIOAuthTokens {
    pub access_token: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refresh_token: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id_token: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plan_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenAISubProviderConfig {
    pub mode: OpenAISubMode,
    pub model: String,
    pub api_key: String,
    pub base_url: String,
    pub codex_base_url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub oauth_tokens: Option<OpenAIOAuthTokens>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HarnessPreset {
    Claude,
    Opencode,
    Codex,
    Antigravity,
    Gemini,
    Copilot,
    Aider,
    Goose,
    Custom,
}

impl HarnessPreset {
    pub fn command_name(self) -> &'static str {
        match self {
            HarnessPreset::Claude => "claude",
            HarnessPreset::Opencode => "opencode",
            HarnessPreset::Codex => "codex",
            HarnessPreset::Antigravity => "agy",
            HarnessPreset::Gemini => "gemini",
            HarnessPreset::Copilot => "copilot",
            HarnessPreset::Aider => "aider",
            HarnessPreset::Goose => "goose",
            HarnessPreset::Custom => "custom",
        }
    }

    /// True when the harness runs strictly in native MCP mode (never Vision-Loop API proxying),
    /// ensuring the external CLI remains the agent harness in compliance with vendor terms.
    pub fn is_mcp_only(self) -> bool {
        matches!(self, HarnessPreset::Antigravity)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HarnessMode {
    Mcp,
    VisionLoop,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalHarnessProviderConfig {
    pub harness: HarnessPreset,
    pub binary_path: String,
    pub mode: HarnessMode,
    pub model: String,
    pub extra_args: String,
    pub custom_command_template: String,
    pub timeout_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OllamaProviderConfig {
    pub base_url: String,
    pub model: String,
    pub num_ctx: u32,
    pub keep_alive: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AutonomyMode {
    Autonomous,
    Confirm,
    Ask,
}

fn default_max_agents_per_session() -> u32 {
    4
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentDefaultsConfig {
    pub active_provider: ProviderId,
    pub autonomy_mode: AutonomyMode,
    pub max_steps: u32,
    pub step_delay_ms: u64,
    pub grid_overlay_for_vision: bool,
    pub screenshot_max_width: u32,
    #[serde(default = "default_true")]
    pub ui_automation_for_agent: bool,
    /// Maximum concurrent collaborative agents permitted on a single remote session (`1..=8`).
    /// Setting this to `1` enforces solo-only mode and hides lead-agent `spawn_agents`.
    #[serde(default = "default_max_agents_per_session")]
    pub max_agents_per_session: u32,
}

fn default_gemini_base_url() -> String {
    "https://generativelanguage.googleapis.com".into()
}

fn default_gemini_model() -> String {
    "gemini-2.5-flash".into()
}

fn default_gemini_max_tokens() -> u32 {
    4096
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GeminiProviderConfig {
    #[serde(default)]
    pub api_key: String,
    #[serde(default = "default_gemini_base_url")]
    pub base_url: String,
    #[serde(default = "default_gemini_model")]
    pub model: String,
    #[serde(default = "default_gemini_max_tokens")]
    pub max_tokens: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking_budget: Option<u32>,
}

impl Default for GeminiProviderConfig {
    fn default() -> Self {
        Self {
            api_key: String::new(),
            base_url: default_gemini_base_url(),
            model: default_gemini_model(),
            max_tokens: default_gemini_max_tokens(),
            thinking_budget: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OpenAICompatAuthStyle {
    #[default]
    Bearer,
    ApiKeyHeader,
    None,
}

fn default_openai_compat_preset() -> String {
    "openrouter".into()
}

fn default_openai_compat_base_url() -> String {
    "https://openrouter.ai/api/v1".into()
}

fn default_openai_compat_model() -> String {
    "google/gemini-2.5-flash".into()
}

fn default_openai_compat_max_tokens() -> u32 {
    2048
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenAICompatProviderConfig {
    #[serde(default = "default_openai_compat_preset")]
    pub preset: String,
    #[serde(default)]
    pub api_key: String,
    #[serde(default)]
    pub auth_style: OpenAICompatAuthStyle,
    #[serde(default = "default_openai_compat_base_url")]
    pub base_url: String,
    #[serde(default = "default_openai_compat_model")]
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_version: Option<String>,
    #[serde(default = "default_openai_compat_max_tokens")]
    pub max_tokens: u32,
    #[serde(default = "default_true")]
    pub supports_tools: bool,
}

impl Default for OpenAICompatProviderConfig {
    fn default() -> Self {
        Self {
            preset: default_openai_compat_preset(),
            api_key: String::new(),
            auth_style: OpenAICompatAuthStyle::Bearer,
            base_url: default_openai_compat_base_url(),
            model: default_openai_compat_model(),
            api_version: None,
            max_tokens: default_openai_compat_max_tokens(),
            supports_tools: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProvidersConfig {
    pub anthropic: AnthropicProviderConfig,
    #[serde(rename = "openai-sub")]
    pub openai_sub: OpenAISubProviderConfig,
    #[serde(default)]
    pub gemini: GeminiProviderConfig,
    #[serde(default, rename = "openai-compat")]
    pub openai_compat: OpenAICompatProviderConfig,
    #[serde(rename = "local-harness")]
    pub local_harness: LocalHarnessProviderConfig,
    pub ollama: OllamaProviderConfig,
}

fn default_true() -> bool {
    true
}

fn default_audio_volume_percent() -> u8 {
    100
}

pub const RELATIVE_MOUSE_SENSITIVITY_MIN_PCT: u16 = 25;
pub const RELATIVE_MOUSE_SENSITIVITY_MAX_PCT: u16 = 300;
pub const RELATIVE_MOUSE_SENSITIVITY_DEFAULT_PCT: u16 = 100;

fn default_relative_mouse_sensitivity_pct() -> u16 {
    RELATIVE_MOUSE_SENSITIVITY_DEFAULT_PCT
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdatePreferences {
    #[serde(default = "default_true")]
    pub check_on_launch: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skipped_version: Option<String>,
}

impl Default for UpdatePreferences {
    fn default() -> Self {
        Self {
            check_on_launch: true,
            skipped_version: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyboardGrabEscapeChord {
    #[default]
    CtrlAltG,
    CtrlAltHome,
    CtrlAltF12,
    ScrollLock,
}

impl KeyboardGrabEscapeChord {
    pub const ALL: [Self; 4] = [
        Self::CtrlAltG,
        Self::CtrlAltHome,
        Self::CtrlAltF12,
        Self::ScrollLock,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::CtrlAltG => "Ctrl+Alt+G",
            Self::CtrlAltHome => "Ctrl+Alt+Home",
            Self::CtrlAltF12 => "Ctrl+Alt+F12",
            Self::ScrollLock => "ScrollLock",
        }
    }

    pub fn short_badge(self) -> &'static str {
        match self {
            Self::CtrlAltG => "Ctrl+Alt+G",
            Self::CtrlAltHome => "Ctrl+Alt+Home",
            Self::CtrlAltF12 => "Ctrl+Alt+F12",
            Self::ScrollLock => "ScrLk",
        }
    }

    pub fn to_u8(self) -> u8 {
        match self {
            Self::CtrlAltG => 0,
            Self::CtrlAltHome => 1,
            Self::CtrlAltF12 => 2,
            Self::ScrollLock => 3,
        }
    }

    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::CtrlAltHome,
            2 => Self::CtrlAltF12,
            3 => Self::ScrollLock,
            _ => Self::CtrlAltG,
        }
    }
}

fn deserialize_escape_chord_or_default<'de, D>(
    deserializer: D,
) -> Result<KeyboardGrabEscapeChord, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let val = serde_json::Value::deserialize(deserializer)?;
    Ok(serde_json::from_value(val).unwrap_or_default())
}

/// Host-side injection strategy for trackpad pinch-to-zoom (`0x38 PinchGestureEvent`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PinchGestureMode {
    /// Universal smooth `Ctrl + High-Res Wheel` (default — works across Chrome, VS Code,
    /// Blender, CAD, Photoshop, and Office without triggering Windows Tablet Touch Mode).
    #[default]
    CtrlWheel,
    /// Native 2-finger synthetic touch (`CreateSyntheticPointerDevice(PT_TOUCH, 2)`) for Direct
    /// Manipulation apps like Photos, OneNote, and Paint (falls back to `Ctrl+Wheel` on Secure Desktop).
    TouchPinch,
}

impl PinchGestureMode {
    pub const ALL: [Self; 2] = [Self::CtrlWheel, Self::TouchPinch];

    pub fn label(self) -> &'static str {
        match self {
            Self::CtrlWheel => "Ctrl + Wheel",
            Self::TouchPinch => "Touch Pinch",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::CtrlWheel => "Ctrl+Wheel",
            Self::TouchPinch => "Touch",
        }
    }
}

fn deserialize_pinch_gesture_mode_or_default<'de, D>(
    deserializer: D,
) -> Result<PinchGestureMode, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let val = serde_json::Value::deserialize(deserializer)?;
    Ok(serde_json::from_value(val).unwrap_or_default())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UiPreferences {
    #[serde(default = "default_true")]
    pub show_sandbox: bool,
    #[serde(default)]
    pub audio_muted: bool,
    #[serde(default = "default_audio_volume_percent")]
    pub audio_volume_percent: u8,
    #[serde(default = "default_true")]
    pub clipboard_auto_sync: bool,
    #[serde(default)]
    pub show_overlays: bool,
    #[serde(default = "default_true")]
    pub remote_cursor_sync: bool,
    #[serde(default, deserialize_with = "deserialize_escape_chord_or_default")]
    pub keyboard_grab_escape_chord: KeyboardGrabEscapeChord,
    #[serde(default = "default_true")]
    pub auto_grab_in_fullscreen: bool,
    #[serde(default)]
    pub fullscreen_pill_pinned: bool,
    #[serde(default = "default_relative_mouse_sensitivity_pct")]
    pub relative_mouse_sensitivity_pct: u16,
    #[serde(default, deserialize_with = "deserialize_pinch_gesture_mode_or_default")]
    pub pinch_gesture_mode: PinchGestureMode,
    #[serde(default = "default_true")]
    pub probe_host_reachability: bool,
    #[serde(default)]
    pub mission_control_group_by_tag: bool,
    #[serde(
        default,
        deserialize_with = "crate::i18n::deserialize_language_preference_or_default"
    )]
    pub language: crate::i18n::LanguagePreference,
}

impl Default for UiPreferences {
    fn default() -> Self {
        Self {
            show_sandbox: true,
            audio_muted: false,
            audio_volume_percent: 100,
            clipboard_auto_sync: true,
            show_overlays: false,
            remote_cursor_sync: true,
            keyboard_grab_escape_chord: KeyboardGrabEscapeChord::default(),
            auto_grab_in_fullscreen: true,
            fullscreen_pill_pinned: false,
            relative_mouse_sensitivity_pct: RELATIVE_MOUSE_SENSITIVITY_DEFAULT_PCT,
            pinch_gesture_mode: PinchGestureMode::default(),
            probe_host_reachability: true,
            mission_control_group_by_tag: false,
            language: crate::i18n::LanguagePreference::System,
        }
    }
}

pub const MAX_HOST_TAGS: usize = 8;
pub const MAX_HOST_TAG_CHARS: usize = 24;

/// Sanitizes an optional host tag list: trims whitespace, strips control & BiDi override
/// characters, caps each tag to `MAX_HOST_TAG_CHARS` Unicode scalar values, deduplicates
/// case-insensitively (preserving first-seen casing), and caps count to `MAX_HOST_TAGS`.
/// Returns `None` if the resulting list is empty.
pub fn sanitize_host_tags(raw: Option<Vec<String>>) -> Option<Vec<String>> {
    let items = raw?;
    let mut out: Vec<String> = Vec::new();
    let mut seen_lower: Vec<String> = Vec::new();
    for tag in items {
        let cleaned: String = tag
            .chars()
            .filter(|&c| {
                !c.is_control()
                    && !matches!(
                        c,
                        '\u{061C}'
                            | '\u{200E}'
                            | '\u{200F}'
                            | '\u{202A}'..='\u{202E}'
                            | '\u{2066}'..='\u{2069}'
                    )
            })
            .collect();
        let trimmed: String = cleaned.trim().chars().take(MAX_HOST_TAG_CHARS).collect();
        let trimmed = trimmed.trim().to_string();
        if trimmed.is_empty() {
            continue;
        }
        let lower = trimmed.to_lowercase();
        if seen_lower.contains(&lower) {
            continue;
        }
        seen_lower.push(lower);
        out.push(trimmed);
        if out.len() >= MAX_HOST_TAGS {
            break;
        }
    }
    if out.is_empty() { None } else { Some(out) }
}

/// Parses a comma-separated tag input string into a sanitized tag list (max `MAX_HOST_TAGS`).
pub fn parse_host_tags_csv(raw: &str) -> Vec<String> {
    let parts: Vec<String> = raw.split(',').map(|s| s.to_string()).collect();
    sanitize_host_tags(Some(parts)).unwrap_or_default()
}

/// Live TCP reachability classification for Mission Control saved host cards.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HostReachabilityState {
    #[default]
    Unknown,
    Online,
    Sleeping,
    Offline,
}

/// Per-host reachability probe result returned by `POST /api/hosts/reachability`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostReachabilityInfo {
    pub host_id: String,
    pub state: HostReachabilityState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latency_ms: Option<u64>,
    pub checked_at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaybookParam {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_value: Option<String>,
    #[serde(default = "default_true")]
    pub required: bool,
    #[serde(default)]
    pub secret: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PlaybookKind {
    #[serde(rename_all = "camelCase")]
    Prompt {
        prompt: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        autonomy_mode: Option<AutonomyMode>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_steps: Option<u32>,
    },
    #[serde(rename_all = "camelCase")]
    ActionSequence {
        steps: Vec<ActionSequenceStepInput>,
        #[serde(default = "default_true")]
        pause_before_submit: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        settle_ms: Option<u64>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Playbook {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// `None` = global playbook available on all hosts; `Some(host_id)` = scoped to a saved host.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub params: Vec<PlaybookParam>,
    pub kind: PlaybookKind,
    #[serde(default)]
    pub builtin: bool,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
}

pub const COMPANION_DEFAULT_PORT: u16 = 4686;
pub const MAX_COMPANION_DEVICES: usize = 16;
pub const MAX_COMPANION_DEVICE_LABEL_CHARS: usize = 48;

fn default_companion_bind() -> String {
    "127.0.0.1".to_string()
}

fn default_companion_port() -> u16 {
    COMPANION_DEFAULT_PORT
}

/// Persisted individually revocable mobile device pairing token for the opt-in
/// Mobile AI Co-Pilot Companion Bridge (`config.json`, sealed at rest by DPAPI / Vault DEK).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompanionDeviceToken {
    pub id: String,
    pub label: String,
    /// Raw `VXDC-...` secret in unlocked RAM; `vxd-dpapi-v1:` / `vxd-pass-v1:` sealed on disk;
    /// cleared immediately in `strip_secrets_for_locked_ram` when the Security Vault locks.
    pub token: String,
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_peer_ip: Option<String>,
}

impl std::fmt::Debug for CompanionDeviceToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CompanionDeviceToken")
            .field("id", &self.id)
            .field("label", &self.label)
            .field("token", &"[REDACTED]")
            .field("created_at", &self.created_at)
            .field("last_used_at", &self.last_used_at)
            .field("last_peer_ip", &self.last_peer_ip)
            .finish()
    }
}

/// Opt-in Mobile AI Co-Pilot Companion Bridge configuration persisted in `config.json`.
/// Disabled by default (`enabled: false`) and bound strictly to loopback (`127.0.0.1:4686`)
/// unless explicitly configured for LAN/Tailscale by the desktop operator.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompanionBridgeConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_companion_bind")]
    pub bind: String,
    #[serde(default = "default_companion_port")]
    pub port: u16,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub devices: Vec<CompanionDeviceToken>,
}

impl Default for CompanionBridgeConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            bind: default_companion_bind(),
            port: default_companion_port(),
            devices: Vec::new(),
        }
    }
}

impl std::fmt::Debug for CompanionBridgeConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CompanionBridgeConfig")
            .field("enabled", &self.enabled)
            .field("bind", &self.bind)
            .field("port", &self.port)
            .field("devices", &self.devices)
            .finish()
    }
}

/// Sanitized non-secret mobile device projection safe for UI & `/api/config` responses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompanionDevicePublicInfo {
    pub id: String,
    pub label: String,
    pub token_preview: String,
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_peer_ip: Option<String>,
    #[serde(default)]
    pub connected: bool,
}

/// Sanitized Mobile Companion Bridge summary exposed in `SanitizedConfig` (zero raw tokens).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SanitizedCompanionBridgeConfig {
    pub enabled: bool,
    pub bind: String,
    pub port: u16,
    pub device_count: usize,
    #[serde(default)]
    pub devices: Vec<CompanionDevicePublicInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppConfig {
    pub hosts: Vec<HostConfig>,
    pub agent: AgentDefaultsConfig,
    pub providers: ProvidersConfig,
    #[serde(default)]
    pub updates: UpdatePreferences,
    #[serde(default)]
    pub ui: UiPreferences,
    #[serde(default)]
    pub vault: VaultConfig,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub playbooks: Vec<Playbook>,
    /// Optional customized global Windows Key Deck shortcuts (`None` uses built-in `WINDOWS_SHORTCUTS`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_deck: Option<Vec<KeyDeckEntry>>,
    /// Opt-in Mobile AI Co-Pilot Companion Bridge settings & paired device tokens (never exported in `.vxdbackup`).
    #[serde(default)]
    pub companion_bridge: CompanionBridgeConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SanitizedAnthropicConfig {
    pub has_api_key: bool,
    pub api_key_preview: String,
    pub base_url: String,
    pub model: String,
    pub max_tokens: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thinking_budget: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SanitizedOpenAISubConfig {
    pub mode: OpenAISubMode,
    pub model: String,
    pub has_api_key: bool,
    pub api_key_preview: String,
    pub base_url: String,
    pub codex_base_url: String,
    pub oauth_connected: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub oauth_account_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub oauth_email: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub oauth_plan_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub oauth_expires_at: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub oauth_source: Option<String>,
    pub codex_cli_auth_found: bool,
    pub codex_cli_auth_path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub codex_cli_email: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub codex_cli_plan_type: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SanitizedGeminiConfig {
    pub has_api_key: bool,
    pub api_key_preview: String,
    pub base_url: String,
    pub model: String,
    pub max_tokens: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thinking_budget: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SanitizedOpenAICompatConfig {
    pub preset: String,
    pub has_api_key: bool,
    pub api_key_preview: String,
    pub auth_style: OpenAICompatAuthStyle,
    pub base_url: String,
    pub model: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api_version: Option<String>,
    pub max_tokens: u32,
    pub supports_tools: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SanitizedProvidersConfig {
    pub anthropic: SanitizedAnthropicConfig,
    #[serde(rename = "openai-sub")]
    pub openai_sub: SanitizedOpenAISubConfig,
    pub gemini: SanitizedGeminiConfig,
    #[serde(rename = "openai-compat")]
    pub openai_compat: SanitizedOpenAICompatConfig,
    #[serde(rename = "local-harness")]
    pub local_harness: LocalHarnessProviderConfig,
    pub ollama: OllamaProviderConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SanitizedConfig {
    pub agent: AgentDefaultsConfig,
    pub providers: SanitizedProvidersConfig,
    #[serde(default)]
    pub updates: UpdatePreferences,
    #[serde(default)]
    pub ui: UiPreferences,
    #[serde(default)]
    pub key_deck: Vec<KeyDeckEntry>,
    #[serde(default)]
    pub companion_bridge: SanitizedCompanionBridgeConfig,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ControlMode {
    Human,
    Copilot,
    Autonomous,
    Watch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum McpApprovalMode {
    Auto,
    ConfirmSubmit,
    ConfirmAll,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum McpActivityStatus {
    AwaitingApproval,
    Running,
    Completed,
    Denied,
    Error,
}

/// Structured metadata derived from the full, unsanitized `DesktopAction` before text/key
/// truncation so Ghost Action Preview preserves submit badges, newline guardrail checks, and exact
/// omitted-character counts without risking double truncation.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionPreviewMeta {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub will_submit: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub has_newline: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hotkey_has_unrecognized_key: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub truncated_text_chars: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub truncated_hotkey_count: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpActivityRecord {
    pub id: String,
    pub tool: String,
    pub label: String,
    pub args_summary: String,
    pub status: McpActivityStatus,
    pub timestamp: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<DesktopAction>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action_meta: Option<ActionPreviewMeta>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_color: Option<String>,
    /// Linked `AgentRunState.run_id` when invoked via a per-run Local Harness MCP grant or tagged run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    /// Optional bounded, single-line sanitized summary of the tool result for Activity inspection.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result_summary: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TimelineActionHighlight {
    pub kind: String,
    pub x: i32,
    pub y: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_x: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_y: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TimelineFrame {
    pub id: String,
    pub timestamp: String,
    pub source: ActionSource,
    pub action_type: String,
    pub label: String,
    pub thumbnail_data_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub desktop_width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub desktop_height: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub highlight: Option<TimelineActionHighlight>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DvrExportFormat {
    #[default]
    Webp,
    Gif,
    Mp4,
    Markdown,
}

impl DvrExportFormat {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Webp => "webp",
            Self::Gif => "gif",
            Self::Mp4 => "mp4",
            Self::Markdown => "md",
        }
    }

    pub fn content_type(self) -> &'static str {
        match self {
            Self::Webp => "image/webp",
            Self::Gif => "image/gif",
            Self::Mp4 => "video/mp4",
            Self::Markdown => "text/markdown; charset=utf-8",
        }
    }

    pub fn is_animated(self) -> bool {
        matches!(self, Self::Webp | Self::Gif | Self::Mp4)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DvrExportOptions {
    #[serde(default)]
    pub format: DvrExportFormat,
    #[serde(default = "default_dvr_frame_delay_ms")]
    pub frame_delay_ms: u32,
    #[serde(default = "default_true")]
    pub include_highlights: bool,
    #[serde(default = "default_true")]
    pub include_hud: bool,
    #[serde(default)]
    pub redact_text_inputs: bool,
    #[serde(default = "default_dvr_export_max_width")]
    pub max_width: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<ScreenRegion>,
}

fn default_dvr_frame_delay_ms() -> u32 {
    850
}

fn default_dvr_export_max_width() -> u32 {
    1280
}

impl Default for DvrExportOptions {
    fn default() -> Self {
        Self {
            format: DvrExportFormat::Webp,
            frame_delay_ms: default_dvr_frame_delay_ms(),
            include_highlights: true,
            include_hud: true,
            redact_text_inputs: false,
            max_width: default_dvr_export_max_width(),
            region: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferredFileInfo {
    pub name: String,
    pub size: u64,
    pub updated_at: String,
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_path: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileTransferState {
    Pending,
    InProgress,
    Paused,
    Completed,
    Cancelled,
    Failed,
}

impl FileTransferState {
    pub fn is_active(self) -> bool {
        matches!(self, Self::Pending | Self::InProgress)
    }

    pub fn is_paused(self) -> bool {
        matches!(self, Self::Paused)
    }

    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Cancelled | Self::Failed)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileTransferProgressInfo {
    pub transfer_id: u64,
    pub direction: crate::desktop::native_proto::FileTransferDirection,
    pub filename: String,
    pub bytes_transferred: u64,
    pub total_bytes: u64,
    pub speed_bytes_per_sec: u64,
    pub status: FileTransferState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relative_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_dir: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch_label: Option<String>,
    #[serde(default)]
    pub batch_files_done: u32,
    #[serde(default)]
    pub batch_files_total: u32,
    #[serde(default)]
    pub resumed_from_bytes: u64,
    #[serde(default)]
    pub can_resume: bool,
    pub updated_at_ms: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NewlineMode {
    ShiftEnter,
    Enter,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TypeMethod {
    Keys,
    Paste,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScreenRegion {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VisualWaitMode {
    Change,
    ChangeThenSettle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScreenshotScope {
    Region,
    Full,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VisualWaitOptions {
    pub mode: Option<VisualWaitMode>,
    pub region: Option<ScreenRegion>,
    pub region_name: Option<String>,
    pub timeout_ms: Option<u64>,
    pub settle_ms: Option<u64>,
    pub poll_interval_ms: Option<u64>,
    pub pixel_delta_threshold: Option<u8>,
    pub min_changed_pixels: Option<u64>,
    pub min_change_percent: Option<f64>,
    pub ignore_caret: Option<bool>,
    pub with_grid: Option<bool>,
    pub screenshot_scope: Option<ScreenshotScope>,
    pub max_width: Option<u32>,
}

#[derive(Debug, Clone)]
pub struct CapturedScreenshot {
    pub buffer: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub image_width: u32,
    pub image_height: u32,
    pub region: ScreenRegion,
}

#[derive(Debug, Clone)]
pub struct VisualWaitResult {
    pub status: &'static str, // "changed" | "settled" | "timeout"
    pub mode: VisualWaitMode,
    pub changed: bool,
    pub settled: bool,
    pub elapsed_ms: u64,
    pub frames_checked: u32,
    pub peak_change_percent: f64,
    pub last_change_percent: f64,
    pub changed_pixels: u64,
    pub changed_bounds: Option<ScreenRegion>,
    pub region: ScreenRegion,
    pub desktop_width: u32,
    pub desktop_height: u32,
    pub input_epoch: u64,
    pub frame_seq: u64,
    pub screenshot: CapturedScreenshot,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionSequenceStepInput {
    pub action: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub args: Option<HashMap<String, serde_json::Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arguments: Option<HashMap<String, serde_json::Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delay_after_ms: Option<u64>,
    #[serde(flatten)]
    pub extra: HashMap<String, serde_json::Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SequenceStepStatus {
    Ok,
    PausedBeforeSubmit,
    Denied,
    Error,
    Skipped,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionSequenceStepResult {
    pub index: usize,
    pub requested_action: String,
    pub status: SequenceStepStatus,
    pub label: String,
    pub duration_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionSequenceStatus {
    Completed,
    PausedBeforeSubmit,
    Error,
}

#[derive(Debug, Clone)]
pub struct ActionSequenceResult {
    pub ok: bool,
    pub status: ActionSequenceStatus,
    pub paused_before_submit: bool,
    pub completed_steps: usize,
    pub total_steps: usize,
    pub steps: Vec<ActionSequenceStepResult>,
    pub checkpoint: Option<CapturedScreenshot>,
    pub checkpoint_error: Option<String>,
    pub checkpoint_input_epoch: u64,
    pub checkpoint_frame_seq: u64,
}

/// Target remote window metadata for window-scoped cooperative agents (Milestone 12).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentWindowTarget {
    pub hwnd: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub process_name: Option<String>,
}

impl AgentWindowTarget {
    /// Strips control/bidi/tag characters and bounds `title` (120 chars) and `process_name` (64 chars).
    pub fn sanitized(&self) -> Self {
        Self {
            hwnd: self.hwnd,
            title: self
                .title
                .as_deref()
                .map(|s| crate::desktop::coop::sanitize_single_line_text(s, 120))
                .filter(|s| !s.is_empty()),
            process_name: self
                .process_name
                .as_deref()
                .map(|s| crate::desktop::coop::sanitize_single_line_text(s, 64))
                .filter(|s| !s.is_empty()),
        }
    }
}

/// Visible top-level remote window descriptor returned by Sandbox or Native v2 Window Control.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteWindowInfo {
    pub hwnd: u64,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub process_name: Option<String>,
    pub rect: ScreenRegion,
    #[serde(default)]
    pub focused: bool,
    #[serde(default)]
    pub minimized: bool,
}

/// Specification of a single collaborative worker proposed by a lead agent via `spawn_agents`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpawnCoAgentSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub goal: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_region: Option<ScreenRegion>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_region_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_window: Option<AgentWindowTarget>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_steps: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActiveInputLease {
    pub holder_id: String,
    pub agent_label: String,
    pub agent_color: String,
    pub action_summary: String,
    pub acquired_at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LeaseWaiterInfo {
    pub holder_id: String,
    pub agent_label: String,
    pub agent_color: String,
    pub action_summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SessionLeaseSnapshot {
    pub input_epoch: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active: Option<ActiveInputLease>,
    #[serde(default)]
    pub waiters: Vec<LeaseWaiterInfo>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CoopBoardKind {
    Note,
    Claim,
    Done,
    Operator,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CoopBoardEntry {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    pub author_label: String,
    pub author_color: String,
    pub kind: CoopBoardKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    pub message: String,
    pub timestamp: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CoopClaimInfo {
    pub target_key: String,
    pub run_id: String,
    pub agent_label: String,
    pub agent_color: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<ScreenRegion>,
    pub claimed_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SessionCoopBoardSnapshot {
    #[serde(default)]
    pub notes: Vec<CoopBoardEntry>,
    #[serde(default)]
    pub claims: Vec<CoopClaimInfo>,
    #[serde(default)]
    pub recent_peer_actions: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SessionCoopSnapshot {
    pub input_epoch: u64,
    pub revision: u64,
    pub lease: SessionLeaseSnapshot,
    pub board: SessionCoopBoardSnapshot,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum DesktopAction {
    #[serde(rename = "click", rename_all = "camelCase")]
    Click {
        x: i32,
        y: i32,
        #[serde(skip_serializing_if = "Option::is_none")]
        button: Option<MouseButton>,
    },
    #[serde(rename = "double_click", rename_all = "camelCase")]
    DoubleClick { x: i32, y: i32 },
    #[serde(rename = "right_click", rename_all = "camelCase")]
    RightClick { x: i32, y: i32 },
    #[serde(rename = "move_mouse", rename_all = "camelCase")]
    MoveMouse { x: i32, y: i32 },
    #[serde(rename = "drag", rename_all = "camelCase")]
    Drag {
        from_x: i32,
        from_y: i32,
        to_x: i32,
        to_y: i32,
    },
    #[serde(rename = "scroll", rename_all = "camelCase")]
    Scroll { x: i32, y: i32, delta_y: i32 },
    #[serde(rename = "type_text", rename_all = "camelCase")]
    TypeText {
        text: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        submit: Option<bool>,
        #[serde(skip_serializing_if = "Option::is_none")]
        newline_mode: Option<NewlineMode>,
        #[serde(skip_serializing_if = "Option::is_none")]
        method: Option<TypeMethod>,
        #[serde(skip_serializing_if = "Option::is_none")]
        restore_clipboard: Option<bool>,
    },
    #[serde(rename = "press_key", rename_all = "camelCase")]
    PressKey { key: String },
    #[serde(rename = "hotkey", rename_all = "camelCase")]
    Hotkey { keys: Vec<String> },
    #[serde(rename = "wait", rename_all = "camelCase")]
    Wait { ms: u64 },
    #[serde(rename = "clipboard_set", rename_all = "camelCase")]
    ClipboardSet { text: String },
    #[serde(rename = "screenshot")]
    Screenshot,
    #[serde(rename = "inspect_ui", rename_all = "camelCase")]
    InspectUi {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        scope: Option<UiInspectScope>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        filter_text: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        roles: Option<Vec<String>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ocr_fallback: Option<OcrFallbackMode>,
    },
    #[serde(rename = "click_element", rename_all = "camelCase")]
    ClickElement {
        #[serde(flatten)]
        target: UiElementSelector,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        button: Option<MouseButton>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        double_click: Option<bool>,
        /// Populated after live semantic resolution for Ghost Preview, guardrails & DVR highlights.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        resolved_x: Option<i32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        resolved_y: Option<i32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        resolved_rect: Option<UiRect>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        resolved_label: Option<String>,
    },
    #[serde(rename = "type_element", rename_all = "camelCase")]
    TypeElement {
        #[serde(flatten)]
        target: UiElementSelector,
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clear_first: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        submit: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        newline_mode: Option<NewlineMode>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        method: Option<TypeMethod>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        restore_clipboard: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        resolved_x: Option<i32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        resolved_y: Option<i32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        resolved_rect: Option<UiRect>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        resolved_label: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        resolved_is_password: Option<bool>,
    },
    #[serde(rename = "focus_window", rename_all = "camelCase")]
    FocusWindow {
        hwnd: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
    },
    #[serde(rename = "post_note", rename_all = "camelCase")]
    PostNote {
        kind: CoopBoardKind,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target: Option<String>,
        #[serde(default)]
        message: String,
    },
    #[serde(rename = "spawn_agents", rename_all = "camelCase")]
    SpawnAgents {
        agents: Vec<SpawnCoAgentSpec>,
    },
    #[serde(rename = "finish", rename_all = "camelCase")]
    Finish {
        summary: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        success: Option<bool>,
    },
}

/// Maximum number of Unicode characters retained in preview text fields (`TypeText`, `ClipboardSet`,
/// `Finish`) carried on `McpActivityRecord` or rendered inside Ghost Action Preview overlays.
pub const MAX_ACTION_PREVIEW_TEXT_CHARS: usize = 240;
/// Maximum number of key tokens retained in `DesktopAction::Hotkey` preview records.
pub const MAX_ACTION_PREVIEW_HOTKEY_KEYS: usize = 32;
/// Maximum number of Unicode characters retained per key token in `PressKey` / `Hotkey` previews.
pub const MAX_ACTION_PREVIEW_KEY_CHARS: usize = 32;

fn split_preview_text(raw: &str, max_chars: usize) -> (String, Option<usize>) {
    let mut iter = raw.chars();
    let head: String = iter.by_ref().take(max_chars).collect();
    let remaining = iter.count();
    (head, (remaining > 0).then_some(remaining))
}

impl DesktopAction {
    /// Clamps pointer and drag coordinates to `[0, width - 1] × [0, height - 1]` so Ghost Action
    /// Preview geometry and `execute_action()` guardrail checks stay 100% consistent.
    pub fn clamp_to_desktop(&self, width: u32, height: u32) -> Self {
        let max_x = width.clamp(1, i32::MAX as u32) as i32 - 1;
        let max_y = height.clamp(1, i32::MAX as u32) as i32 - 1;
        let clamp_x = |n: i32| n.clamp(0, max_x);
        let clamp_y = |n: i32| n.clamp(0, max_y);

        match self {
            DesktopAction::MoveMouse { x, y } => DesktopAction::MoveMouse {
                x: clamp_x(*x),
                y: clamp_y(*y),
            },
            DesktopAction::Click { x, y, button } => DesktopAction::Click {
                x: clamp_x(*x),
                y: clamp_y(*y),
                button: *button,
            },
            DesktopAction::DoubleClick { x, y } => DesktopAction::DoubleClick {
                x: clamp_x(*x),
                y: clamp_y(*y),
            },
            DesktopAction::RightClick { x, y } => DesktopAction::RightClick {
                x: clamp_x(*x),
                y: clamp_y(*y),
            },
            DesktopAction::Drag {
                from_x,
                from_y,
                to_x,
                to_y,
            } => DesktopAction::Drag {
                from_x: clamp_x(*from_x),
                from_y: clamp_y(*from_y),
                to_x: clamp_x(*to_x),
                to_y: clamp_y(*to_y),
            },
            DesktopAction::Scroll { x, y, delta_y } => DesktopAction::Scroll {
                x: clamp_x(*x),
                y: clamp_y(*y),
                delta_y: *delta_y,
            },
            DesktopAction::ClickElement {
                target,
                button,
                double_click,
                resolved_x,
                resolved_y,
                resolved_rect,
                resolved_label,
            } => {
                let mut t = target.clone();
                t.fallback_x = t.fallback_x.map(clamp_x);
                t.fallback_y = t.fallback_y.map(clamp_y);
                DesktopAction::ClickElement {
                    target: t,
                    button: *button,
                    double_click: *double_click,
                    resolved_x: resolved_x.map(clamp_x),
                    resolved_y: resolved_y.map(clamp_y),
                    resolved_rect: *resolved_rect,
                    resolved_label: resolved_label.clone(),
                }
            }
            DesktopAction::TypeElement {
                target,
                text,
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
            } => {
                let mut t = target.clone();
                t.fallback_x = t.fallback_x.map(clamp_x);
                t.fallback_y = t.fallback_y.map(clamp_y);
                DesktopAction::TypeElement {
                    target: t,
                    text: text.clone(),
                    clear_first: *clear_first,
                    submit: *submit,
                    newline_mode: *newline_mode,
                    method: *method,
                    restore_clipboard: *restore_clipboard,
                    resolved_x: resolved_x.map(clamp_x),
                    resolved_y: resolved_y.map(clamp_y),
                    resolved_rect: *resolved_rect,
                    resolved_label: resolved_label.clone(),
                    resolved_is_password: *resolved_is_password,
                }
            }
            other => other.clone(),
        }
    }

    /// Produces a bounded, display-safe copy of this action plus structured `ActionPreviewMeta`
    /// evaluated on the full unsanitized payload (preserving submit classification, newline
    /// detection, and exact omitted character/key counts without baking suffixes into `.text`).
    pub fn prepare_for_preview(&self) -> (Self, ActionPreviewMeta) {
        let will_submit = classify_submit_action(self).is_some();
        let mut meta = ActionPreviewMeta {
            will_submit,
            has_newline: matches!(
                self,
                DesktopAction::TypeText { text, .. } | DesktopAction::TypeElement { text, .. }
                    if text.contains('\n') || text.contains('\r')
            ),
            hotkey_has_unrecognized_key: matches!(
                self,
                DesktopAction::Hotkey { keys }
                    if keys.iter().any(|k| crate::desktop::keysyms::resolve_keysym(k).is_none())
            ),
            truncated_text_chars: None,
            truncated_hotkey_count: None,
        };

        let sanitized = match self {
            DesktopAction::TypeText {
                text,
                submit,
                newline_mode,
                method,
                restore_clipboard,
            } => {
                let (head, omitted) = split_preview_text(text, MAX_ACTION_PREVIEW_TEXT_CHARS);
                meta.truncated_text_chars = omitted;
                DesktopAction::TypeText {
                    text: head,
                    submit: *submit,
                    newline_mode: *newline_mode,
                    method: *method,
                    restore_clipboard: *restore_clipboard,
                }
            }
            DesktopAction::ClipboardSet { text } => {
                let (head, omitted) = split_preview_text(text, MAX_ACTION_PREVIEW_TEXT_CHARS);
                meta.truncated_text_chars = omitted;
                DesktopAction::ClipboardSet { text: head }
            }
            DesktopAction::Finish { summary, success } => {
                let (head, omitted) = split_preview_text(summary, MAX_ACTION_PREVIEW_TEXT_CHARS);
                meta.truncated_text_chars = omitted;
                DesktopAction::Finish {
                    summary: head,
                    success: *success,
                }
            }
            DesktopAction::PressKey { key } => {
                let (head, omitted) = split_preview_text(key.trim(), MAX_ACTION_PREVIEW_KEY_CHARS);
                let display_key = if omitted.is_some() {
                    format!("{head}…")
                } else {
                    head
                };
                DesktopAction::PressKey { key: display_key }
            }
            DesktopAction::Hotkey { keys } => {
                if keys.len() > MAX_ACTION_PREVIEW_HOTKEY_KEYS {
                    meta.truncated_hotkey_count = Some(keys.len() - MAX_ACTION_PREVIEW_HOTKEY_KEYS);
                }
                let bounded: Vec<String> = keys
                    .iter()
                    .take(MAX_ACTION_PREVIEW_HOTKEY_KEYS)
                    .map(|k| {
                        let (head, omitted) =
                            split_preview_text(k.trim(), MAX_ACTION_PREVIEW_KEY_CHARS);
                        if omitted.is_some() {
                            format!("{head}…")
                        } else {
                            head
                        }
                    })
                    .collect();
                DesktopAction::Hotkey { keys: bounded }
            }
            DesktopAction::ClickElement {
                target,
                button,
                double_click,
                resolved_x,
                resolved_y,
                resolved_rect,
                resolved_label,
            } => DesktopAction::ClickElement {
                target: target.clone().sanitized(),
                button: *button,
                double_click: *double_click,
                resolved_x: *resolved_x,
                resolved_y: *resolved_y,
                resolved_rect: resolved_rect.map(UiRect::sanitized),
                resolved_label: resolved_label
                    .as_deref()
                    .map(|s| split_preview_text(s, 120).0),
            },
            DesktopAction::TypeElement {
                target,
                text,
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
            } => {
                let is_pwd = resolved_is_password.unwrap_or(false)
                    || crate::desktop::ui_tree::is_selector_password_sensitive(target, None);
                let (head, omitted) = if is_pwd {
                    ("••••".to_string(), None)
                } else {
                    split_preview_text(text, MAX_ACTION_PREVIEW_TEXT_CHARS)
                };
                meta.truncated_text_chars = omitted;
                DesktopAction::TypeElement {
                    target: target.clone().sanitized(),
                    text: head,
                    clear_first: *clear_first,
                    submit: *submit,
                    newline_mode: *newline_mode,
                    method: *method,
                    restore_clipboard: *restore_clipboard,
                    resolved_x: *resolved_x,
                    resolved_y: *resolved_y,
                    resolved_rect: resolved_rect.map(UiRect::sanitized),
                    resolved_label: resolved_label
                        .as_deref()
                        .map(|s| split_preview_text(s, 120).0),
                    resolved_is_password: is_pwd.then_some(true).or(*resolved_is_password),
                }
            }
            DesktopAction::FocusWindow { hwnd, title } => DesktopAction::FocusWindow {
                hwnd: *hwnd,
                title: title
                    .as_deref()
                    .map(|s| crate::desktop::coop::sanitize_single_line_text(s, 120))
                    .filter(|s| !s.is_empty()),
            },
            DesktopAction::PostNote {
                kind,
                target,
                message,
            } => {
                let (msg_head, omitted) = split_preview_text(message, MAX_ACTION_PREVIEW_TEXT_CHARS);
                meta.truncated_text_chars = omitted;
                DesktopAction::PostNote {
                    kind: *kind,
                    target: target
                        .as_deref()
                        .map(|s| crate::desktop::coop::sanitize_single_line_text(s, 80))
                        .filter(|s| !s.is_empty()),
                    message: crate::desktop::coop::sanitize_single_line_text(
                        &msg_head,
                        MAX_ACTION_PREVIEW_TEXT_CHARS,
                    ),
                }
            }
            DesktopAction::SpawnAgents { agents } => {
                let mut total_omitted = 0usize;
                let bounded: Vec<SpawnCoAgentSpec> = agents
                    .iter()
                    .take(crate::desktop::coop::MAX_AGENTS_PER_SESSION_HARD_CAP as usize)
                    .map(|spec| {
                        let (goal_head, omitted) =
                            split_preview_text(&spec.goal, MAX_ACTION_PREVIEW_TEXT_CHARS);
                        if let Some(n) = omitted {
                            total_omitted = total_omitted.saturating_add(n);
                        }
                        let clean_label = spec
                            .label
                            .as_deref()
                            .map(crate::desktop::coop::sanitize_agent_label)
                            .filter(|s| !s.is_empty());
                        SpawnCoAgentSpec {
                            label: clean_label,
                            goal: goal_head,
                            workspace_region: spec.workspace_region,
                            workspace_region_name: spec
                                .workspace_region_name
                                .as_deref()
                                .map(|s| crate::desktop::coop::sanitize_single_line_text(s, 64))
                                .filter(|s| !s.is_empty()),
                            target_window: spec
                                .target_window
                                .as_ref()
                                .map(AgentWindowTarget::sanitized),
                            max_steps: spec.max_steps.map(|m| m.clamp(1, 50)),
                        }
                    })
                    .collect();
                if total_omitted > 0 {
                    meta.truncated_text_chars = Some(total_omitted);
                }
                DesktopAction::SpawnAgents { agents: bounded }
            }
            other => other.clone(),
        };

        (sanitized, meta)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ActionSource {
    Human,
    Agent,
    Api,
    Mcp,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordedAction {
    pub id: String,
    pub timestamp: String,
    pub source: ActionSource,
    pub action: DesktopAction,
    pub label: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentStepStatus {
    Thinking,
    AwaitingApproval,
    Executing,
    StaleRetried,
    Completed,
    Denied,
    Error,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentStepRecord {
    pub id: String,
    pub step_number: u32,
    pub timestamp: String,
    pub status: AgentStepStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thought: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub assistant_text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub action: Option<DesktopAction>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub action_summary: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub screenshot_data_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentRunStatus {
    Running,
    Paused,
    AwaitingApproval,
    Completed,
    Stopped,
    Error,
}

impl AgentRunStatus {
    /// Returns `true` when the run is currently in flight (`Running`, `AwaitingApproval`, or `Paused`).
    pub fn is_live(self) -> bool {
        matches!(self, Self::Running | Self::AwaitingApproval | Self::Paused)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentRunState {
    pub run_id: String,
    pub session_id: String,
    pub goal: String,
    pub provider: ProviderId,
    pub model: String,
    pub autonomy_mode: AutonomyMode,
    pub max_steps: u32,
    pub status: AgentRunStatus,
    pub started_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub final_summary: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub steps: Vec<AgentStepRecord>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pending_approval_step_id: Option<String>,
    /// Parent lead run ID when spawned via `spawn_agents` (enforces strict depth-1 delegation).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_run_id: Option<String>,
    /// Human-readable agent identity badge (e.g. `"Agent 1"`, `"Sky Painter"`, `"Left Chrome"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_label: Option<String>,
    /// Distinct `#rrggbb` accent color assigned from the 8-color cooperative palette.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_color: Option<String>,
    /// Optional spatial workspace rectangle scoping this agent's observations and diffs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_region: Option<ScreenRegion>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_region_name: Option<String>,
    /// Optional target remote Win32/Sandbox window atomically focused inside each input lease.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_window: Option<AgentWindowTarget>,
    /// Count of turns cleanly re-grounded due to screenshot freshness detection.
    #[serde(default)]
    pub stale_retries: u32,
    /// Owning conversation thread ID (`ConversationThread.id`) for multi-turn task continuity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<String>,
    /// User message ID inside `thread_id` that initiated this run (omitted on child co-agents).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_message_id: Option<String>,
    /// Assistant message ID inside `thread_id` that renders this run's response and summary.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assistant_message_id: Option<String>,
    /// Optional earlier message ID quoted by the initiating user turn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_to_message_id: Option<String>,
    /// Count of MCP tool calls attributed to this run (used for Local CLI Harness execution summaries).
    #[serde(default)]
    pub tool_call_count: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThreadMessageRole {
    User,
    Assistant,
    System,
}

/// Persisted execution summary attached to an assistant thread message so completed runs remain
/// inspectable across restarts and link straight to the Activity view when clicked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunExecutionSummary {
    pub run_id: String,
    pub status: AgentRunStatus,
    #[serde(default)]
    pub step_count: u32,
    #[serde(default)]
    pub tool_call_count: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// A single chronological message inside a host-scoped `ConversationThread`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadMessage {
    pub id: String,
    pub thread_id: String,
    pub role: ThreadMessageRole,
    pub content: String,
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_to_message_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_quote_preview: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_agent_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<ProviderId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution_summary: Option<RunExecutionSummary>,
}

/// One ongoing conversation per task, per remote host (`host_id`).
/// A completed `AgentRunState` does not close the thread; follow-ups append chronologically.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationThread {
    pub id: String,
    pub host_id: String,
    pub title: String,
    #[serde(default)]
    pub title_edited: bool,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_thread_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_message_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_thread_title: Option<String>,
    #[serde(default)]
    pub archived: bool,
    #[serde(default)]
    pub messages: Vec<ThreadMessage>,
}

/// Lightweight thread metadata returned in selector lists.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadSummary {
    pub id: String,
    pub host_id: String,
    pub title: String,
    pub title_edited: bool,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_thread_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_message_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_thread_title: Option<String>,
    pub archived: bool,
    pub message_count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_message_preview: Option<String>,
}

/// Live per-session network, frame rate, and optional remote host resource telemetry.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SessionTelemetry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rtt_ms: Option<u32>,
    #[serde(default)]
    pub fps: f32,
    #[serde(default)]
    pub rx_bytes_per_sec: u64,
    #[serde(default)]
    pub audio_bytes_per_sec: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_cpu_percent: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_ram_used_mb: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_ram_total_mb: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_ram_percent: Option<f32>,
    /// Cumulative QUIC lost packets reported by `quinn::ConnectionStats` (QUIC sessions only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quic_lost_packets: Option<u64>,
    /// Active QUIC congestion window in bytes (QUIC sessions only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quic_cwnd_bytes: Option<u64>,
}

/// Lightweight metadata describing the latest synced clipboard image on a session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipboardImageMeta {
    pub width: u32,
    pub height: u32,
    pub bytes_len: usize,
    pub sha256_hex: String,
    pub updated_at: String,
}

/// Active exponential-backoff auto-reconnect status exposed to UI and REST/MCP observers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReconnectStatus {
    pub attempt: u32,
    pub max_attempts: u32,
    pub next_retry_at_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalPendingStatus {
    pub timeout_secs: u32,
    pub expires_at_ms: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SessionRecordingFormat {
    #[default]
    Mp4,
    Mkv,
}

impl SessionRecordingFormat {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Mp4 => "mp4",
            Self::Mkv => "mkv",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Mp4 => "MP4",
            Self::Mkv => "MKV",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionRecordingOptions {
    #[serde(default)]
    pub format: SessionRecordingFormat,
    #[serde(default = "default_true")]
    pub include_audio: bool,
}

impl Default for SessionRecordingOptions {
    fn default() -> Self {
        Self {
            format: SessionRecordingFormat::Mp4,
            include_audio: true,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionRecordingStatus {
    pub recording: bool,
    pub awaiting_keyframe: bool,
    pub format: SessionRecordingFormat,
    pub include_audio: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub codec: Option<ActiveVideoCodec>,
    pub width: u32,
    pub height: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at_ms: Option<i64>,
    pub duration_ms: u64,
    pub video_frames: u64,
    pub audio_frames: u64,
    pub bytes_written: u64,
    pub dropped_packets: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_completed_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notice: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionInfo {
    pub id: String,
    pub host_id: String,
    pub host_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_version: Option<String>,
    pub protocol: HostProtocol,
    pub width: u32,
    pub height: u32,
    pub connected: bool,
    pub browser_attached: bool,
    pub headless_ready: bool,
    pub control_mode: ControlMode,
    pub mcp_approval_mode: McpApprovalMode,
    pub monitor_preset: MonitorPreset,
    pub created_at: String,
    pub last_activity_at: String,
    pub clipboard_text: String,
    pub recorded_action_count: usize,
    pub timeline_count: usize,
    #[serde(default)]
    pub remote_monitors: Vec<MonitorInfo>,
    #[serde(default)]
    pub active_monitor_index: u32,
    #[serde(default)]
    pub audio_supported: bool,
    #[serde(default)]
    pub audio_allowed: bool,
    #[serde(default)]
    pub audio_active: bool,
    #[serde(default)]
    pub audio_streaming: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_status_message: Option<String>,
    #[serde(default)]
    pub clipboard_image_supported: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clipboard_image: Option<ClipboardImageMeta>,
    #[serde(default)]
    pub telemetry_supported: bool,
    #[serde(default)]
    pub ui_automation_supported: bool,
    #[serde(default)]
    pub ui_automation_allowed: bool,
    #[serde(default)]
    pub window_control_supported: bool,
    #[serde(default)]
    pub relative_mouse_supported: bool,
    #[serde(default)]
    pub pen_input_supported: bool,
    #[serde(default)]
    pub precision_gesture_supported: bool,
    #[serde(default)]
    pub remote_update_supported: bool,
    #[serde(default)]
    pub remote_update_allowed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_install_mode: Option<HostInstallMode>,
    #[serde(default)]
    pub cursor_shape_supported: bool,
    #[serde(default)]
    pub multi_monitor_supported: bool,
    #[serde(default)]
    pub file_transfer_v2_supported: bool,
    #[serde(default)]
    pub max_chunked_file_bytes: u64,
    #[serde(default)]
    pub power_actions_supported: bool,
    #[serde(default)]
    pub power_actions_allowed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_mac_address: Option<String>,
    #[serde(default)]
    pub display_resize_supported: bool,
    #[serde(default)]
    pub display_resize_allowed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub headless_display: Option<HeadlessDisplayStatus>,
    #[serde(default)]
    pub display_mode_modified: bool,
    #[serde(default)]
    pub privacy_curtain_supported: bool,
    #[serde(default)]
    pub privacy_curtain_allowed: bool,
    #[serde(default)]
    pub privacy_curtain_active: bool,
    #[serde(default)]
    pub privacy_curtain_local_input_locked: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_pending: Option<ApprovalPendingStatus>,
    #[serde(default)]
    pub video_codec_supported: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video_codec: Option<VideoCodecStatusPayload>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video_decoder_diag: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub subscribed_monitors: Vec<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_update: Option<Box<HostUpdateStatusPayload>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub telemetry: Option<SessionTelemetry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reconnect: Option<ReconnectStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_role: Option<TokenRole>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_expires_at: Option<String>,
    #[serde(default = "default_true")]
    pub input_allowed: bool,
    #[serde(default = "default_true")]
    pub clipboard_allowed: bool,
    #[serde(default = "default_true")]
    pub files_allowed: bool,
    /// When tunneled through an SSH jump host, carries `"user@jump-host:port"` (zero secrets).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh_jump_via: Option<String>,
    /// Live zero-re-encode MP4/MKV session video recording status.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video_recording: Option<SessionRecordingStatus>,
    /// Post-auth attended support on-screen annotation capability (`0x39`/`0x47`).
    #[serde(default)]
    pub annotations_supported: bool,
    #[serde(default)]
    pub annotations_allowed: bool,
    #[serde(default)]
    pub annotations_active: bool,
    #[serde(default)]
    pub annotations_captured_in_video: bool,
    /// Post-auth attended support Host ↔ Client ephemeral chat capability (`0x3A`/`0x48`).
    #[serde(default)]
    pub support_chat_supported: bool,
    #[serde(default)]
    pub support_chat_allowed: bool,
    #[serde(default)]
    pub support_chat_count: usize,
    #[serde(default)]
    pub support_chat_last_id: u64,
    /// Post-auth opt-in ConPTY Integrated Remote Shell capability (`0x3B`/`0x3C`/`0x49`/`0x4A`).
    #[serde(default)]
    pub remote_shell_supported: bool,
    #[serde(default)]
    pub remote_shell_allowed: bool,
    /// Post-auth Remote File Browser, recursive folders & resumable sync capability (`0x3D`/`0x4B`).
    #[serde(default)]
    pub file_browser_supported: bool,
    #[serde(default)]
    pub file_browser_allowed: bool,
    /// Active negotiated transport kind (`Quic`, `Tcp`, or `SshTcp`) when connected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_transport: Option<ActiveTransportKind>,
    /// Direct RDP `RDPDR` redirected drive active state (`\\tsclient\VersyxDesk`).
    #[serde(default)]
    pub rdp_drive_enabled: bool,
    #[serde(default)]
    pub rdp_drive_read_only: bool,
    /// Local host path backing `\\tsclient\VersyxDesk` on Direct RDP (strictly redacted on MCP).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rdp_shared_dir: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum SessionStreamEvent {
    #[serde(rename = "session_update")]
    SessionUpdate { session: Box<SessionInfo> },
    #[serde(rename = "agent_cursor", rename_all = "camelCase")]
    AgentCursor {
        x: i32,
        y: i32,
        action: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        from_x: Option<i32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        from_y: Option<i32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        run_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent_label: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent_color: Option<String>,
        timestamp: i64,
    },
    #[serde(rename = "agent_lease_update", rename_all = "camelCase")]
    AgentLeaseUpdate {
        session_id: String,
        lease: SessionLeaseSnapshot,
    },
    #[serde(rename = "coop_board_update", rename_all = "camelCase")]
    CoopBoardUpdate {
        session_id: String,
        board: SessionCoopBoardSnapshot,
    },
    #[serde(rename = "agent_hud")]
    AgentHud {
        text: String,
        kind: String, // "key" | "type" | "info" | "warning"
        timestamp: i64,
    },
    #[serde(rename = "agent_run_update")]
    AgentRunUpdate { run: AgentRunState },
    #[serde(rename = "agent_step_update", rename_all = "camelCase")]
    AgentStepUpdate {
        run_id: String,
        step: AgentStepRecord,
    },
    #[serde(rename = "recorded_action")]
    RecordedAction { record: RecordedAction },
    #[serde(rename = "clipboard_update", rename_all = "camelCase")]
    ClipboardUpdate {
        text: String,
        #[serde(default)]
        from_remote: bool,
    },
    #[serde(rename = "clipboard_image_update", rename_all = "camelCase")]
    ClipboardImageUpdate {
        meta: ClipboardImageMeta,
        #[serde(default)]
        from_remote: bool,
    },
    #[serde(rename = "telemetry_update")]
    TelemetryUpdate { telemetry: SessionTelemetry },
    #[serde(rename = "host_update_status")]
    HostUpdateStatus { status: HostUpdateStatusPayload },
    #[serde(rename = "mcp_activity")]
    McpActivity { activity: McpActivityRecord },
    #[serde(rename = "timeline_frame")]
    TimelineFrame { frame: TimelineFrame },
    #[serde(rename = "file_transferred")]
    FileTransferred { file: TransferredFileInfo },
    #[serde(rename = "file_transfer_progress")]
    FileTransferProgress {
        transfer: Box<FileTransferProgressInfo>,
    },
    #[serde(rename = "file_transfers_cleared", rename_all = "camelCase")]
    FileTransfersCleared { transfer_ids: Vec<u64> },
    #[serde(rename = "display_mode_update")]
    DisplayModeUpdate {
        response: Box<DisplayModeResponsePayload>,
    },
    #[serde(rename = "privacy_curtain_status")]
    PrivacyCurtainStatus {
        status: PrivacyCurtainStatusPayload,
    },
    #[serde(rename = "video_codec_status")]
    VideoCodecStatus {
        status: VideoCodecStatusPayload,
    },
    #[serde(rename = "recording_status")]
    RecordingStatus {
        status: Box<SessionRecordingStatus>,
    },
    #[serde(rename = "annotation_status")]
    AnnotationStatus {
        status: AnnotationStatusPayload,
    },
    #[serde(rename = "support_chat_message")]
    SupportChatMessage {
        message: Box<SupportChatEventPayload>,
    },
    #[serde(rename = "support_chat_cleared")]
    SupportChatCleared,
    #[serde(rename = "region_watcher_update")]
    RegionWatcherUpdate {
        watcher: Box<RegionWatcherInfo>,
    },
    #[serde(rename = "region_watcher_triggered")]
    RegionWatcherTriggered {
        alert: Box<RegionWatcherAlert>,
    },
}

/// Raw RGBA8888 frame buffer shared cheaply across framebuffer, Sandbox, and GPUI viewport.
#[derive(Debug, Clone)]
pub struct RgbaFrame {
    pub width: u32,
    pub height: u32,
    /// Tightly packed RGBA bytes (width * height * 4)
    pub data: Arc<Vec<u8>>,
    pub seq: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PendingApprovalKind {
    AgentStep,
    McpCall,
}

/// Unified cross-session pending approval item covering both built-in Co-Pilot (`AgentStep`)
/// and external MCP Co-Pilot (`McpCall`) approval gates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingApprovalItem {
    pub kind: PendingApprovalKind,
    pub session_id: String,
    pub host_id: String,
    pub host_name: String,
    /// `step_id` for `AgentStep`, `activity_id` for `McpCall`.
    pub item_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_color: Option<String>,
    pub label: String,
    pub action_summary: String,
    pub timestamp: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FleetTargetState {
    Queued,
    Connecting,
    Running,
    AwaitingApproval,
    PausedBeforeSubmit,
    Completed,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FleetTargetStatus {
    pub host_id: String,
    pub host_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    pub state: FleetTargetState,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completed_steps: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_steps: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FleetDispatchStatus {
    Running,
    Completed,
    PartialFailure,
    Failed,
    Cancelled,
}

/// Live & historical record of a multi-host batch Playbook dispatch (strictly human-only;
/// never stores plaintext `secret: true` parameter values).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FleetDispatchRun {
    pub dispatch_id: String,
    pub playbook_id: String,
    pub playbook_name: String,
    /// `"prompt"` or `"action_sequence"`.
    pub kind: String,
    pub status: FleetDispatchStatus,
    pub started_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<String>,
    pub display_summary: String,
    pub targets: Vec<FleetTargetStatus>,
}

fn default_watcher_quiet_ms() -> u64 {
    3_000
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OcrMatchMode {
    #[default]
    Contains,
    Exact,
    Wildcard,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RegionWatcherTrigger {
    #[serde(rename_all = "camelCase")]
    VisualSettle {
        #[serde(default = "default_watcher_quiet_ms")]
        quiet_ms: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        change_threshold: Option<f64>,
        #[serde(default = "default_true")]
        require_change_first: bool,
    },
    #[serde(rename_all = "camelCase")]
    VisualChange {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        change_threshold: Option<f64>,
    },
    #[serde(rename_all = "camelCase")]
    OcrMatch {
        pattern: String,
        #[serde(default)]
        match_mode: OcrMatchMode,
        #[serde(default)]
        case_sensitive: bool,
        #[serde(default)]
        invert: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RegionWatcherStatus {
    Armed,
    Paused,
    Triggered,
    /// Reserved for fatal/unrecoverable watcher errors (transient OCR errors keep `Armed` + `last_error`).
    Error,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegionWatcherInfo {
    pub id: String,
    pub session_id: String,
    pub host_id: String,
    pub host_name: String,
    pub name: String,
    pub region: ScreenRegion,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region_name: Option<String>,
    pub trigger: RegionWatcherTrigger,
    pub poll_interval_ms: u64,
    pub cooldown_ms: u64,
    pub repeating: bool,
    pub notify_toast: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trigger_playbook_id: Option<String>,
    pub status: RegionWatcherStatus,
    pub trigger_count: u32,
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_checked_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_triggered_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_diff_ratio: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_ocr_snippet: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegionWatcherAlert {
    pub alert_id: String,
    pub watcher_id: String,
    pub watcher_name: String,
    pub session_id: String,
    pub host_id: String,
    pub host_name: String,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ocr_snippet: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff_ratio: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playbook_triggered: Option<String>,
    pub notify_toast: bool,
    pub timestamp: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubmitKind {
    TypeSubmit,
    KeySubmit,
    HotkeySubmit,
}

/// Pure, cross-platform classification of whether a [`DesktopAction`] submits a form/prompt.
/// Shared by both `DesktopAction::prepare_for_preview` (desktop + mobile) and `agent::tools`.
pub fn classify_submit_action(action: &DesktopAction) -> Option<SubmitKind> {
    match action {
        DesktopAction::TypeText {
            text,
            submit,
            newline_mode,
            method,
            ..
        }
        | DesktopAction::TypeElement {
            text,
            submit,
            newline_mode,
            method,
            ..
        } => {
            if *submit == Some(true) {
                return Some(SubmitKind::TypeSubmit);
            }
            let has_newline = text.contains('\n') || text.contains('\r');
            if has_newline
                && (*newline_mode == Some(NewlineMode::Enter)
                    || *method == Some(TypeMethod::Paste))
            {
                return Some(SubmitKind::TypeSubmit);
            }
            None
        }
        DesktopAction::PressKey { key } => {
            let k: String = key
                .trim()
                .to_lowercase()
                .chars()
                .filter(|c| !c.is_whitespace() && *c != '_' && *c != '-')
                .collect();
            if k == "enter" || k == "return" {
                Some(SubmitKind::KeySubmit)
            } else {
                None
            }
        }
        DesktopAction::Hotkey { keys } => {
            let normalized: Vec<String> = keys
                .iter()
                .map(|k| {
                    k.trim()
                        .to_lowercase()
                        .chars()
                        .filter(|c| !c.is_whitespace() && *c != '_' && *c != '-')
                        .collect()
                })
                .collect();
            let has_enter = normalized.iter().any(|k| k == "enter" || k == "return");
            if !has_enter {
                return None;
            }
            let non_enter: Vec<&String> = normalized
                .iter()
                .filter(|k| k.as_str() != "enter" && k.as_str() != "return")
                .collect();
            let is_shift_only = !non_enter.is_empty()
                && non_enter
                    .iter()
                    .all(|k| matches!(k.as_str(), "shift" | "shiftleft" | "shiftright"));
            if is_shift_only {
                None
            } else {
                Some(SubmitKind::HotkeySubmit)
            }
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssh_tunnel_config_debug_redacts_all_secret_fields() {
        let cfg = SshTunnelConfig {
            enabled: true,
            jump_host: "198.51.100.10".into(),
            jump_port: 2222,
            username: "ops".into(),
            auth_method: SshAuthMethod::PrivateKey,
            private_key_path: Some("/keys/id_ed25519".into()),
            private_key_pem: Some(
                "-----BEGIN OPENSSH PRIVATE KEY-----\nDEMO-SECRET-PEM-NEVER-LOG\n-----END OPENSSH PRIVATE KEY-----".into(),
            ),
            key_passphrase: Some("demo-secret-passphrase-never-log".into()),
            password: Some("demo-secret-password-never-log".into()),
            pinned_host_key_sha256: Some("SHA256:demo-pin".into()),
            use_known_hosts: true,
        };
        let rendered = format!("{cfg:?}");
        assert!(!rendered.contains("DEMO-SECRET-PEM-NEVER-LOG"));
        assert!(!rendered.contains("demo-secret-passphrase-never-log"));
        assert!(!rendered.contains("demo-secret-password-never-log"));
        assert!(rendered.contains("private_key_pem: Some(\"[REDACTED]\")"));
        assert!(rendered.contains("key_passphrase: Some(\"[REDACTED]\")"));
        assert!(rendered.contains("password: Some(\"[REDACTED]\")"));
        assert!(rendered.contains("198.51.100.10"));

        let empty = SshTunnelConfig::default();
        let empty_rendered = format!("{empty:?}");
        assert!(empty_rendered.contains("private_key_pem: None"));
        assert!(empty_rendered.contains("key_passphrase: None"));
        assert!(empty_rendered.contains("password: None"));
    }

    #[test]
    fn classify_submit_action_and_prepare_for_preview_match_cross_platform() {
        let shift_enter = DesktopAction::Hotkey {
            keys: vec!["Shift".into(), "Enter".into()],
        };
        assert_eq!(classify_submit_action(&shift_enter), None);
        assert!(!shift_enter.prepare_for_preview().1.will_submit);

        let ctrl_enter = DesktopAction::Hotkey {
            keys: vec!["Ctrl".into(), "Return".into()],
        };
        assert_eq!(
            classify_submit_action(&ctrl_enter),
            Some(SubmitKind::HotkeySubmit)
        );
        assert!(ctrl_enter.prepare_for_preview().1.will_submit);

        let spaced_enter = DesktopAction::PressKey {
            key: " Return ".into(),
        };
        assert_eq!(
            classify_submit_action(&spaced_enter),
            Some(SubmitKind::KeySubmit)
        );
        assert!(spaced_enter.prepare_for_preview().1.will_submit);

        let paste_newline = DesktopAction::TypeText {
            text: "line1\nline2".into(),
            submit: None,
            newline_mode: None,
            method: Some(TypeMethod::Paste),
            restore_clipboard: None,
        };
        assert_eq!(
            classify_submit_action(&paste_newline),
            Some(SubmitKind::TypeSubmit)
        );
        assert!(paste_newline.prepare_for_preview().1.will_submit);

        let enter_newline = DesktopAction::TypeText {
            text: "line1\nline2".into(),
            submit: None,
            newline_mode: Some(NewlineMode::Enter),
            method: Some(TypeMethod::Keys),
            restore_clipboard: None,
        };
        assert_eq!(
            classify_submit_action(&enter_newline),
            Some(SubmitKind::TypeSubmit)
        );
        assert!(enter_newline.prepare_for_preview().1.will_submit);
    }
}
