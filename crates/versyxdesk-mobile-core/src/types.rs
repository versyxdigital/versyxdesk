use crate::error::MobileError;
use versyxdesk_core::desktop::discovery::{
    CompanionPairingUri, DiscoveredHost, DiscoverySource, PairingUri, VersyxPairingUri,
};
use versyxdesk_core::desktop::hdr::HdrToneMapOperator;
use versyxdesk_core::desktop::native_proto::{
    ActiveVideoCodec, AnnotationPoint, AnnotationStatusPayload, DisplayModeEntry,
    DisplayModeResponsePayload, FileBrowserResponsePayload, GamepadDriverState, GamepadErrorCode,
    GamepadEventPayload, GamepadStatusKind, GamepadStatusPayload, NativePenEvent,
    NativePinchGestureEvent, PenPhase, PinchPhase, PowerActionKind, PowerActionResultPayload,
    PrivacyCurtainStatusPayload, RemoteBrowseEntry, RemoteCursorShape, RemoteFileEntry,
    RemoteShellKind, RemoteWalkFileEntry, StandardCursorKind, SupportChatEventPayload,
    SupportChatSender, TokenRole, TouchContact, TouchPhase, VideoCodecConfigPayload,
    VideoCodecMode, VideoCodecStatusPayload,
};
use versyxdesk_core::desktop::ssh_tunnel::{MAX_SSH_PRIVATE_KEY_BYTES, SshHostKeyProbe};
use versyxdesk_core::store::config::{SANDBOX_HOST_ID, is_valid_host_id};
use versyxdesk_core::types::{
    ActiveTransportKind, HostConfig, HostProtocol, HostReachabilityInfo, HostReachabilityState,
    KeyDeckEntry, MonitorInfo, NativeTransportMode, RdpSecurity, SessionTelemetry, SshAuthMethod,
    SshTunnelConfig,
};

// ============================================================================
// Connection & Host Configuration
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum MobileProtocol {
    Native,
    Rdp,
    Vnc,
}

impl MobileProtocol {
    pub fn from_core(p: HostProtocol) -> Option<Self> {
        match p {
            HostProtocol::Native => Some(Self::Native),
            HostProtocol::Rdp => Some(Self::Rdp),
            HostProtocol::Vnc => Some(Self::Vnc),
            HostProtocol::Sandbox => None,
        }
    }

    pub fn into_core(self) -> HostProtocol {
        match self {
            Self::Native => HostProtocol::Native,
            Self::Rdp => HostProtocol::Rdp,
            Self::Vnc => HostProtocol::Vnc,
        }
    }

    pub fn default_port(self) -> u16 {
        match self {
            Self::Native => versyxdesk_core::desktop::native_proto::NATIVE_DEFAULT_PORT,
            Self::Rdp => 3389,
            Self::Vnc => 5900,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum MobileTransportMode {
    Auto,
    Quic,
    Tcp,
}

impl From<MobileTransportMode> for NativeTransportMode {
    fn from(m: MobileTransportMode) -> Self {
        match m {
            MobileTransportMode::Auto => Self::Auto,
            MobileTransportMode::Quic => Self::Quic,
            MobileTransportMode::Tcp => Self::Tcp,
        }
    }
}

impl From<NativeTransportMode> for MobileTransportMode {
    fn from(m: NativeTransportMode) -> Self {
        match m {
            NativeTransportMode::Auto => Self::Auto,
            NativeTransportMode::Quic => Self::Quic,
            NativeTransportMode::Tcp => Self::Tcp,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum MobileActiveTransport {
    Tcp,
    Quic,
    SshTcp,
}

impl From<ActiveTransportKind> for MobileActiveTransport {
    fn from(k: ActiveTransportKind) -> Self {
        match k {
            ActiveTransportKind::Tcp => Self::Tcp,
            ActiveTransportKind::Quic => Self::Quic,
            ActiveTransportKind::SshTcp => Self::SshTcp,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum MobileRdpSecurity {
    Any,
    Nla,
    Tls,
    Rdp,
}

impl From<MobileRdpSecurity> for RdpSecurity {
    fn from(s: MobileRdpSecurity) -> Self {
        match s {
            MobileRdpSecurity::Any => Self::Any,
            MobileRdpSecurity::Nla => Self::Nla,
            MobileRdpSecurity::Tls => Self::Tls,
            MobileRdpSecurity::Rdp => Self::Rdp,
        }
    }
}

impl From<RdpSecurity> for MobileRdpSecurity {
    fn from(s: RdpSecurity) -> Self {
        match s {
            RdpSecurity::Any | RdpSecurity::Vmconnect => Self::Any,
            RdpSecurity::Nla => Self::Nla,
            RdpSecurity::Tls => Self::Tls,
            RdpSecurity::Rdp => Self::Rdp,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum MobileSshAuthMethod {
    PrivateKey,
    Password,
}

impl From<MobileSshAuthMethod> for SshAuthMethod {
    fn from(m: MobileSshAuthMethod) -> Self {
        match m {
            MobileSshAuthMethod::PrivateKey => Self::PrivateKey,
            MobileSshAuthMethod::Password => Self::Password,
        }
    }
}

impl From<SshAuthMethod> for MobileSshAuthMethod {
    fn from(m: SshAuthMethod) -> Self {
        match m {
            SshAuthMethod::PrivateKey => Self::PrivateKey,
            SshAuthMethod::Password => Self::Password,
        }
    }
}

/// SSH jump-host / bastion tunnel configuration for mobile sessions (in-memory Keychain/Keystore
/// PEM supported via `private_key_pem`, bounded at `1 MiB`).
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct MobileSshTunnelConfig {
    pub enabled: bool,
    pub jump_host: String,
    pub jump_port: u16,
    pub username: String,
    pub auth_method: MobileSshAuthMethod,
    pub private_key_pem: Option<String>,
    pub key_passphrase: Option<String>,
    pub password: Option<String>,
    pub pinned_host_key_sha256: Option<String>,
    pub use_known_hosts: bool,
}

impl std::fmt::Debug for MobileSshTunnelConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MobileSshTunnelConfig")
            .field("enabled", &self.enabled)
            .field("jump_host", &self.jump_host)
            .field("jump_port", &self.jump_port)
            .field("username", &self.username)
            .field("auth_method", &self.auth_method)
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

impl TryFrom<MobileSshTunnelConfig> for SshTunnelConfig {
    type Error = MobileError;

    fn try_from(cfg: MobileSshTunnelConfig) -> Result<Self, Self::Error> {
        if let Some(ref pem) = cfg.private_key_pem
            && pem.len() > MAX_SSH_PRIVATE_KEY_BYTES as usize
        {
            return Err(MobileError::invalid(format!(
                "SSH privateKeyPem exceeds maximum size of {MAX_SSH_PRIVATE_KEY_BYTES} bytes."
            )));
        }
        Ok(Self {
            enabled: cfg.enabled,
            jump_host: cfg.jump_host.trim().to_string(),
            jump_port: if cfg.jump_port == 0 { 22 } else { cfg.jump_port },
            username: cfg.username.trim().to_string(),
            auth_method: cfg.auth_method.into(),
            private_key_path: None,
            private_key_pem: cfg.private_key_pem.filter(|s| !s.is_empty()),
            key_passphrase: cfg.key_passphrase.filter(|s| !s.is_empty()),
            password: cfg.password.filter(|s| !s.is_empty()),
            pinned_host_key_sha256: cfg
                .pinned_host_key_sha256
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
            use_known_hosts: cfg.use_known_hosts,
        })
    }
}

impl From<SshTunnelConfig> for MobileSshTunnelConfig {
    fn from(cfg: SshTunnelConfig) -> Self {
        Self {
            enabled: cfg.enabled,
            jump_host: cfg.jump_host,
            jump_port: if cfg.jump_port == 0 { 22 } else { cfg.jump_port },
            username: cfg.username,
            auth_method: cfg.auth_method.into(),
            private_key_pem: cfg.private_key_pem.filter(|s| !s.is_empty()),
            key_passphrase: cfg.key_passphrase.filter(|s| !s.is_empty()),
            password: cfg.password.filter(|s| !s.is_empty()),
            pinned_host_key_sha256: cfg.pinned_host_key_sha256.filter(|s| !s.is_empty()),
            use_known_hosts: cfg.use_known_hosts,
        }
    }
}

/// Complete target host + mobile client configuration passed to `MobileDesktopSession::connect`.
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct MobileHostConfig {
    pub protocol: MobileProtocol,
    pub hostname: String,
    pub port: u16,
    pub name: Option<String>,
    pub username: Option<String>,
    pub password: Option<String>,
    pub domain: Option<String>,
    pub rdp_security: MobileRdpSecurity,
    pub ignore_cert: bool,
    pub pinned_cert_sha256: Option<String>,
    pub transport_mode: MobileTransportMode,
    pub width: u32,
    pub height: u32,
    pub dpi: u32,
    pub enable_audio: bool,
    pub ssh_tunnel: Option<MobileSshTunnelConfig>,
    pub client_name: Option<String>,
    pub hardware_video_h264: bool,
    pub hardware_video_hevc: bool,
    pub multi_monitor_video: bool,
    pub initial_video_config: Option<MobileVideoCodecConfig>,
    pub auto_reconnect: bool,
    pub enable_touch_input: bool,
    pub enable_gamepad: bool,
    pub enable_mobile_abr: bool,
}

impl std::fmt::Debug for MobileHostConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MobileHostConfig")
            .field("protocol", &self.protocol)
            .field("hostname", &self.hostname)
            .field("port", &self.port)
            .field("name", &self.name)
            .field("username", &self.username)
            .field("password", &self.password.as_ref().map(|_| "[REDACTED]"))
            .field("domain", &self.domain)
            .field("rdp_security", &self.rdp_security)
            .field("ignore_cert", &self.ignore_cert)
            .field("pinned_cert_sha256", &self.pinned_cert_sha256)
            .field("transport_mode", &self.transport_mode)
            .field("width", &self.width)
            .field("height", &self.height)
            .field("dpi", &self.dpi)
            .field("enable_audio", &self.enable_audio)
            .field("ssh_tunnel", &self.ssh_tunnel)
            .field("client_name", &self.client_name)
            .field("hardware_video_h264", &self.hardware_video_h264)
            .field("hardware_video_hevc", &self.hardware_video_hevc)
            .field("multi_monitor_video", &self.multi_monitor_video)
            .field("auto_reconnect", &self.auto_reconnect)
            .field("enable_touch_input", &self.enable_touch_input)
            .field("enable_gamepad", &self.enable_gamepad)
            .field("enable_mobile_abr", &self.enable_mobile_abr)
            .finish()
    }
}

impl MobileHostConfig {
    pub fn to_core_host_config(&self) -> Result<HostConfig, MobileError> {
        let hostname = self.hostname.trim().to_string();
        if hostname.is_empty() {
            return Err(MobileError::invalid("Host hostname cannot be empty."));
        }
        if self.port == 0 {
            return Err(MobileError::invalid("Host port must be in 1..=65535."));
        }
        let ssh_tunnel = match self.ssh_tunnel.clone() {
            Some(ssh) => Some(SshTunnelConfig::try_from(ssh)?),
            None => None,
        };
        let protocol = match self.protocol {
            MobileProtocol::Native => HostProtocol::Native,
            MobileProtocol::Rdp => HostProtocol::Rdp,
            MobileProtocol::Vnc => HostProtocol::Vnc,
        };
        let now = chrono::Utc::now().to_rfc3339();
        Ok(HostConfig {
            id: "mobile-session".to_string(),
            name: self
                .name
                .clone()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| hostname.clone()),
            description: None,
            protocol,
            hostname,
            port: self.port,
            username: self.username.clone(),
            password: self.password.clone(),
            domain: self.domain.clone(),
            security: Some(self.rdp_security.into()),
            ignore_cert: Some(self.ignore_cert),
            pinned_cert_sha256: self
                .pinned_cert_sha256
                .clone()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
            mac_address: None,
            wol_broadcast: None,
            width: Some(self.width.clamp(320, 7680)),
            height: Some(self.height.clamp(240, 4320)),
            dpi: Some(self.dpi.clamp(72, 480)),
            resize_method: None,
            monitor_preset: None,
            enable_wallpaper: Some(true),
            enable_font_smoothing: Some(true),
            enable_desktop_composition: Some(true),
            enable_audio: Some(self.enable_audio),
            color_depth: Some(24),
            saved_regions: None,
            guardrails: None,
            key_deck: None,
            ssh_tunnel,
            transport_mode: if protocol == HostProtocol::Native {
                Some(self.transport_mode.into())
            } else {
                None
            },
            rdp_monitor_layout: None,
            rdp_drive_redirection: None,
            rdp_shared_dir: None,
            rdp_drive_read_only: None,
            tags: None,
            created_at: now.clone(),
            updated_at: now,
        })
    }
}

// ============================================================================
// Video, Tile Overlays, RGBA Frames & Cursor
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum MobileVideoCodecMode {
    Auto,
    Tiles,
    H264,
    Hevc,
}

impl From<MobileVideoCodecMode> for VideoCodecMode {
    fn from(m: MobileVideoCodecMode) -> Self {
        match m {
            MobileVideoCodecMode::Auto => Self::Auto,
            MobileVideoCodecMode::Tiles => Self::Tiles,
            MobileVideoCodecMode::H264 => Self::H264,
            MobileVideoCodecMode::Hevc => Self::Hevc,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum MobileActiveVideoCodec {
    Tiles,
    H264,
    Hevc,
}

impl From<ActiveVideoCodec> for MobileActiveVideoCodec {
    fn from(c: ActiveVideoCodec) -> Self {
        match c {
            ActiveVideoCodec::Tiles => Self::Tiles,
            ActiveVideoCodec::H264 => Self::H264,
            ActiveVideoCodec::Hevc => Self::Hevc,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum MobileHdrToneMap {
    Aces,
    Reinhard,
}

impl From<MobileHdrToneMap> for HdrToneMapOperator {
    fn from(m: MobileHdrToneMap) -> Self {
        match m {
            MobileHdrToneMap::Aces => Self::Aces,
            MobileHdrToneMap::Reinhard => Self::Reinhard,
        }
    }
}

impl From<HdrToneMapOperator> for MobileHdrToneMap {
    fn from(m: HdrToneMapOperator) -> Self {
        match m {
            HdrToneMapOperator::Aces => Self::Aces,
            HdrToneMapOperator::Reinhard => Self::Reinhard,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MobileVideoCodecConfig {
    pub mode: MobileVideoCodecMode,
    pub max_bitrate_kbps: u32,
    pub lossless_text_refinement: bool,
    pub hdr_tone_map: MobileHdrToneMap,
    pub min_bitrate_kbps: u32,
    pub max_fps: u32,
    pub keyframe_interval_secs: u32,
    pub low_bandwidth_profile: bool,
}

impl From<MobileVideoCodecConfig> for VideoCodecConfigPayload {
    fn from(c: MobileVideoCodecConfig) -> Self {
        Self {
            mode: c.mode.into(),
            max_bitrate_kbps: c.max_bitrate_kbps,
            lossless_text_refinement: c.lossless_text_refinement,
            hdr_tone_map: c.hdr_tone_map.into(),
            min_bitrate_kbps: c.min_bitrate_kbps,
            max_fps: c.max_fps,
            keyframe_interval_secs: c.keyframe_interval_secs,
            low_bandwidth_profile: c.low_bandwidth_profile,
        }
        .sanitized()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MobileVideoCodecStatus {
    pub active_codec: MobileActiveVideoCodec,
    pub hardware_accelerated: bool,
    pub encoder_name: Option<String>,
    pub target_bitrate_kbps: u32,
    pub lossless_text_refinement: bool,
    pub h264_supported: bool,
    pub hevc_supported: bool,
    pub hdr_active: bool,
    pub hdr_tone_map: MobileHdrToneMap,
    pub zero_copy_gpu: bool,
    pub active_video_monitors: u32,
    pub min_bitrate_kbps: u32,
    pub effective_fps: u32,
    pub low_bandwidth_profile: bool,
}

impl From<VideoCodecStatusPayload> for MobileVideoCodecStatus {
    fn from(s: VideoCodecStatusPayload) -> Self {
        Self {
            active_codec: s.active_codec.into(),
            hardware_accelerated: s.hardware_accelerated,
            encoder_name: s.encoder_name,
            target_bitrate_kbps: s.target_bitrate_kbps,
            lossless_text_refinement: s.lossless_text_refinement,
            h264_supported: s.h264_supported,
            hevc_supported: s.hevc_supported,
            hdr_active: s.hdr_active,
            hdr_tone_map: s.hdr_tone_map.into(),
            zero_copy_gpu: s.zero_copy_gpu,
            active_video_monitors: s.active_video_monitors,
            min_bitrate_kbps: s.min_bitrate_kbps,
            effective_fps: s.effective_fps,
            low_bandwidth_profile: s.low_bandwidth_profile,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MobileVideoFrame {
    pub monitor_index: u32,
    pub codec: MobileActiveVideoCodec,
    pub width: u32,
    pub height: u32,
    pub seq: u64,
    pub is_keyframe: bool,
    pub bitrate_kbps: u32,
    pub annex_b: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct MobileMoveRect {
    pub src_x: i32,
    pub src_y: i32,
    pub dst_x: i32,
    pub dst_y: i32,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MobileTilePatch {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MobileTileOverlay {
    pub monitor_index: u32,
    pub frame_width: u32,
    pub frame_height: u32,
    pub seq: u64,
    pub is_full_frame: bool,
    pub moves: Vec<MobileMoveRect>,
    pub tiles: Vec<MobileTilePatch>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MobileRgbaFrame {
    pub monitor_index: u32,
    pub width: u32,
    pub height: u32,
    pub seq: u64,
    pub rgba: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MobileCursorShape {
    pub shape_id: u64,
    pub visible: bool,
    pub standard_kind: String,
    pub width: u16,
    pub height: u16,
    pub hotspot_x: u16,
    pub hotspot_y: u16,
    pub rgba: Option<Vec<u8>>,
}

impl From<&RemoteCursorShape> for MobileCursorShape {
    fn from(c: &RemoteCursorShape) -> Self {
        let standard_kind = match c.standard {
            StandardCursorKind::Custom => "custom",
            StandardCursorKind::Arrow => "arrow",
            StandardCursorKind::IBeam => "i_beam",
            StandardCursorKind::PointingHand => "pointing_hand",
            StandardCursorKind::Crosshair => "crosshair",
            StandardCursorKind::ResizeWe => "resize_we",
            StandardCursorKind::ResizeNs => "resize_ns",
            StandardCursorKind::ResizeNwse => "resize_nwse",
            StandardCursorKind::ResizeNesw => "resize_nesw",
            StandardCursorKind::ResizeAll => "resize_all",
            StandardCursorKind::NotAllowed => "not_allowed",
            StandardCursorKind::Wait => "wait",
            StandardCursorKind::AppStarting => "app_starting",
            StandardCursorKind::Help => "help",
            StandardCursorKind::UpArrow => "up_arrow",
            StandardCursorKind::Hidden => "hidden",
        }
        .to_string();
        Self {
            shape_id: c.shape_id,
            visible: c.visible,
            standard_kind,
            width: c.width,
            height: c.height,
            hotspot_x: c.hotspot_x,
            hotspot_y: c.hotspot_y,
            rgba: c.rgba.as_ref().map(|arc| (**arc).clone()),
        }
    }
}

// ============================================================================
// Audio
// ============================================================================

#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum MobileAudioPacket {
    Opus { seq: u32, payload: Vec<u8> },
    PcmStereo48k { seq: u32, samples: Vec<f32> },
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MobileAudioStatus {
    pub supported: bool,
    pub allowed: bool,
    pub active: bool,
    pub message: Option<String>,
}

// ============================================================================
// Session State, Capabilities, Monitors & Telemetry
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum MobileSessionState {
    Connecting,
    ApprovalPending {
        timeout_secs: u32,
    },
    Connected,
    Reconnecting {
        attempt: u32,
        max_attempts: u32,
        delay_ms: u64,
        reason: String,
    },
    Disconnected {
        reason: Option<String>,
        recoverable: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MobileMonitorInfo {
    pub index: u32,
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub is_primary: bool,
    pub is_hdr: bool,
}

impl From<MonitorInfo> for MobileMonitorInfo {
    fn from(m: MonitorInfo) -> Self {
        Self {
            index: m.index,
            name: m.name,
            x: m.x,
            y: m.y,
            width: m.width,
            height: m.height,
            is_primary: m.primary,
            is_hdr: m.hdr,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum MobileTokenRole {
    Owner,
    SupportGuest,
    AiAgent,
    ViewOnly,
    Custom,
}

impl From<TokenRole> for MobileTokenRole {
    fn from(r: TokenRole) -> Self {
        match r {
            TokenRole::Owner => Self::Owner,
            TokenRole::SupportGuest => Self::SupportGuest,
            TokenRole::AiAgent => Self::AiAgent,
            TokenRole::ViewOnly => Self::ViewOnly,
            TokenRole::Custom => Self::Custom,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MobileSessionCapabilities {
    pub protocol: MobileProtocol,
    pub width: u32,
    pub height: u32,
    pub host_name: String,
    pub host_version: Option<String>,
    pub monitors: Vec<MobileMonitorInfo>,
    pub active_monitor: u32,
    pub active_transport: MobileActiveTransport,
    pub token_role: Option<MobileTokenRole>,
    pub token_label: Option<String>,
    pub token_expires_at: Option<String>,
    pub input_allowed: bool,
    pub clipboard_allowed: bool,
    pub files_allowed: bool,
    pub audio_supported: bool,
    pub audio_allowed: bool,
    pub clipboard_image_supported: bool,
    pub cursor_shape_supported: bool,
    pub multi_monitor_supported: bool,
    pub file_transfer_v2_supported: bool,
    pub max_chunked_file_bytes: u64,
    pub power_actions_supported: bool,
    pub power_actions_allowed: bool,
    pub host_mac_address: Option<String>,
    pub display_resize_supported: bool,
    pub display_resize_allowed: bool,
    pub privacy_curtain_supported: bool,
    pub privacy_curtain_allowed: bool,
    pub privacy_curtain_active: bool,
    pub privacy_curtain_local_input_locked: bool,
    pub video_h264_supported: bool,
    pub video_hevc_supported: bool,
    pub video_encoder_name: Option<String>,
    pub relative_mouse_supported: bool,
    pub pen_input_supported: bool,
    pub precision_gesture_supported: bool,
    pub annotations_supported: bool,
    pub annotations_allowed: bool,
    pub support_chat_supported: bool,
    pub support_chat_allowed: bool,
    pub remote_shell_supported: bool,
    pub remote_shell_allowed: bool,
    pub file_browser_supported: bool,
    pub file_browser_allowed: bool,
    pub touch_input_supported: bool,
    pub gamepad_supported: bool,
    pub gamepad_allowed: bool,
    pub gamepad_driver_available: bool,
    pub mobile_abr_supported: bool,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct MobileTelemetry {
    pub rtt_ms: Option<u32>,
    pub fps: f32,
    pub rx_bytes_per_sec: u64,
    pub audio_bytes_per_sec: u64,
    pub host_cpu_percent: Option<f32>,
    pub host_ram_used_mb: Option<u64>,
    pub host_ram_total_mb: Option<u64>,
    pub host_ram_percent: Option<f32>,
    pub quic_lost_packets: Option<u64>,
    pub quic_cwnd_bytes: Option<u64>,
}

impl From<SessionTelemetry> for MobileTelemetry {
    fn from(t: SessionTelemetry) -> Self {
        Self {
            rtt_ms: t.rtt_ms,
            fps: t.fps,
            rx_bytes_per_sec: t.rx_bytes_per_sec,
            audio_bytes_per_sec: t.audio_bytes_per_sec,
            host_cpu_percent: t.host_cpu_percent,
            host_ram_used_mb: t.host_ram_used_mb,
            host_ram_total_mb: t.host_ram_total_mb,
            host_ram_percent: t.host_ram_percent,
            quic_lost_packets: t.quic_lost_packets,
            quic_cwnd_bytes: t.quic_cwnd_bytes,
        }
    }
}

// ============================================================================
// Mobile Input Payloads (Touch, Gamepad, Pen, Pinch)
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum MobileTouchPhase {
    Down,
    Move,
    Up,
    Cancel,
}

impl From<MobileTouchPhase> for TouchPhase {
    fn from(p: MobileTouchPhase) -> Self {
        match p {
            MobileTouchPhase::Down => Self::Down,
            MobileTouchPhase::Move => Self::Move,
            MobileTouchPhase::Up => Self::Up,
            MobileTouchPhase::Cancel => Self::Cancel,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct MobileTouchContact {
    pub contact_id: u32,
    pub phase: MobileTouchPhase,
    pub flags: u8,
    pub x: i32,
    pub y: i32,
    pub contact_width: u16,
    pub contact_height: u16,
    pub pressure: u16,
}

impl From<MobileTouchContact> for TouchContact {
    fn from(c: MobileTouchContact) -> Self {
        Self {
            contact_id: c.contact_id,
            phase: c.phase.into(),
            flags: c.flags,
            x: c.x,
            y: c.y,
            contact_width: c.contact_width,
            contact_height: c.contact_height,
            pressure: c.pressure,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct MobileGamepadReport {
    pub slot: u8,
    pub connected: bool,
    pub buttons: u16,
    pub left_trigger: u8,
    pub right_trigger: u8,
    pub thumb_lx: i16,
    pub thumb_ly: i16,
    pub thumb_rx: i16,
    pub thumb_ry: i16,
    pub seq: u16,
}

impl From<MobileGamepadReport> for GamepadEventPayload {
    fn from(r: MobileGamepadReport) -> Self {
        Self {
            slot: r.slot,
            connected: r.connected,
            buttons: r.buttons,
            left_trigger: r.left_trigger,
            right_trigger: r.right_trigger,
            thumb_lx: r.thumb_lx,
            thumb_ly: r.thumb_ly,
            thumb_rx: r.thumb_rx,
            thumb_ry: r.thumb_ry,
            seq: r.seq,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum MobileGamepadStatusKind {
    Policy,
    SlotState,
    Rumble,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum MobileGamepadDriverState {
    NotInstalled,
    Ready,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MobileGamepadStatus {
    pub kind: MobileGamepadStatusKind,
    pub allowed: bool,
    pub driver_state: MobileGamepadDriverState,
    pub slot: Option<u8>,
    pub connected: bool,
    pub active_slots_mask: u8,
    pub led_number: Option<u8>,
    pub large_motor: u8,
    pub small_motor: u8,
    pub error_code: Option<String>,
    pub message: Option<String>,
}

impl From<GamepadStatusPayload> for MobileGamepadStatus {
    fn from(s: GamepadStatusPayload) -> Self {
        let kind = match s.kind {
            GamepadStatusKind::Policy => MobileGamepadStatusKind::Policy,
            GamepadStatusKind::SlotState => MobileGamepadStatusKind::SlotState,
            GamepadStatusKind::Rumble => MobileGamepadStatusKind::Rumble,
            GamepadStatusKind::Error => MobileGamepadStatusKind::Error,
        };
        let driver_state = match s.driver_state {
            GamepadDriverState::NotInstalled => MobileGamepadDriverState::NotInstalled,
            GamepadDriverState::Ready => MobileGamepadDriverState::Ready,
            GamepadDriverState::Error => MobileGamepadDriverState::Error,
        };
        let error_code = s.code.map(|c| {
            match c {
                GamepadErrorCode::PolicyDisabled => "policy_disabled",
                GamepadErrorCode::DriverMissing => "driver_missing",
                GamepadErrorCode::SlotBusy => "slot_busy",
                GamepadErrorCode::IoError => "io_error",
            }
            .to_string()
        });
        Self {
            kind,
            allowed: s.allowed,
            driver_state,
            slot: s.slot,
            connected: s.connected,
            active_slots_mask: s.active_slots_mask,
            led_number: s.led_number,
            large_motor: s.large_motor,
            small_motor: s.small_motor,
            error_code,
            message: s.message,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum MobilePenPhase {
    HoverEnter,
    HoverMove,
    Down,
    Move,
    Up,
    HoverLeave,
    Cancel,
}

impl From<MobilePenPhase> for PenPhase {
    fn from(p: MobilePenPhase) -> Self {
        match p {
            MobilePenPhase::HoverEnter => Self::HoverEnter,
            MobilePenPhase::HoverMove => Self::HoverMove,
            MobilePenPhase::Down => Self::Down,
            MobilePenPhase::Move => Self::Move,
            MobilePenPhase::Up => Self::Up,
            MobilePenPhase::HoverLeave => Self::HoverLeave,
            MobilePenPhase::Cancel => Self::Cancel,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct MobilePenEvent {
    pub monitor_index: u32,
    pub x: i32,
    pub y: i32,
    pub phase: MobilePenPhase,
    pub pen_flags: u8,
    pub pressure: u16,
    pub tilt_x: i8,
    pub tilt_y: i8,
    pub rotation: u16,
}

impl From<MobilePenEvent> for NativePenEvent {
    fn from(e: MobilePenEvent) -> Self {
        Self {
            monitor_index: e.monitor_index,
            x: e.x,
            y: e.y,
            phase: e.phase.into(),
            pen_flags: e.pen_flags,
            pressure: e.pressure,
            tilt_x: e.tilt_x,
            tilt_y: e.tilt_y,
            rotation: e.rotation,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum MobilePinchPhase {
    Start,
    Update,
    End,
    Cancel,
}

impl From<MobilePinchPhase> for PinchPhase {
    fn from(p: MobilePinchPhase) -> Self {
        match p {
            MobilePinchPhase::Start => Self::Start,
            MobilePinchPhase::Update => Self::Update,
            MobilePinchPhase::End => Self::End,
            MobilePinchPhase::Cancel => Self::Cancel,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct MobilePinchGesture {
    pub monitor_index: u32,
    pub x: i32,
    pub y: i32,
    pub phase: MobilePinchPhase,
    pub flags: u8,
    pub scale_delta_ppm: i32,
}

impl From<MobilePinchGesture> for NativePinchGestureEvent {
    fn from(g: MobilePinchGesture) -> Self {
        Self {
            monitor_index: g.monitor_index,
            x: g.x,
            y: g.y,
            phase: g.phase.into(),
            flags: g.flags,
            scale_delta_ppm: g.scale_delta_ppm,
        }
    }
}

// ============================================================================
// Controls, Power, Display, Curtain, Annotations, Support Chat, Shell, Files
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum MobilePowerAction {
    Lock,
    Sleep,
    Restart,
}

impl From<MobilePowerAction> for PowerActionKind {
    fn from(a: MobilePowerAction) -> Self {
        match a {
            MobilePowerAction::Lock => Self::Lock,
            MobilePowerAction::Sleep => Self::Sleep,
            MobilePowerAction::Restart => Self::Restart,
        }
    }
}

impl From<PowerActionKind> for MobilePowerAction {
    fn from(a: PowerActionKind) -> Self {
        match a {
            PowerActionKind::Lock => Self::Lock,
            PowerActionKind::Sleep => Self::Sleep,
            PowerActionKind::Restart => Self::Restart,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MobilePowerActionResult {
    pub ok: bool,
    pub action: MobilePowerAction,
    pub message: String,
    pub error: Option<String>,
}

impl From<PowerActionResultPayload> for MobilePowerActionResult {
    fn from(r: PowerActionResultPayload) -> Self {
        Self {
            ok: r.ok,
            action: r.action.into(),
            message: r.message,
            error: r.error,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MobilePrivacyCurtainStatus {
    pub allowed: bool,
    pub active: bool,
    pub local_input_locked: bool,
    pub message: Option<String>,
    pub error: Option<String>,
}

impl From<PrivacyCurtainStatusPayload> for MobilePrivacyCurtainStatus {
    fn from(s: PrivacyCurtainStatusPayload) -> Self {
        Self {
            allowed: s.allowed,
            active: s.active,
            local_input_locked: s.local_input_locked,
            message: s.message,
            error: s.error,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MobileAnnotationStatus {
    pub allowed: bool,
    pub active: bool,
    pub captured_in_video: bool,
    pub message: Option<String>,
    pub error: Option<String>,
}

impl From<AnnotationStatusPayload> for MobileAnnotationStatus {
    fn from(s: AnnotationStatusPayload) -> Self {
        Self {
            allowed: s.allowed,
            active: s.active,
            captured_in_video: s.captured_in_video,
            message: s.message,
            error: s.error,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MobileSupportChatMessage {
    pub id: u64,
    pub sender: String,
    pub sender_name: String,
    pub text: String,
    pub timestamp_ms: i64,
    pub client_msg_id: Option<String>,
}

impl From<SupportChatEventPayload> for MobileSupportChatMessage {
    fn from(e: SupportChatEventPayload) -> Self {
        let sender = match e.sender {
            SupportChatSender::Host => "host",
            SupportChatSender::Client => "client",
            SupportChatSender::System => "system",
        }
        .to_string();
        Self {
            id: e.id,
            sender,
            sender_name: e.sender_name,
            text: e.text,
            timestamp_ms: e.timestamp_ms,
            client_msg_id: e.client_msg_id,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum MobileRemoteShellKind {
    PowerShell,
    WindowsPowerShell,
    Cmd,
}

impl From<MobileRemoteShellKind> for RemoteShellKind {
    fn from(k: MobileRemoteShellKind) -> Self {
        match k {
            MobileRemoteShellKind::PowerShell => Self::PowerShell,
            MobileRemoteShellKind::WindowsPowerShell => Self::WindowsPowerShell,
            MobileRemoteShellKind::Cmd => Self::Cmd,
        }
    }
}

impl From<RemoteShellKind> for MobileRemoteShellKind {
    fn from(k: RemoteShellKind) -> Self {
        match k {
            RemoteShellKind::PowerShell => Self::PowerShell,
            RemoteShellKind::WindowsPowerShell => Self::WindowsPowerShell,
            RemoteShellKind::Cmd => Self::Cmd,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum MobileShellEvent {
    Opened {
        shell_id: u32,
        shell_kind: MobileRemoteShellKind,
        shell_label: String,
        cwd: Option<String>,
    },
    Output {
        shell_id: u32,
        data: Vec<u8>,
    },
    Exited {
        shell_id: u32,
        exit_code: Option<i32>,
        reason: Option<String>,
    },
    PolicyChanged {
        allowed: bool,
        message: Option<String>,
    },
    Error {
        shell_id: u32,
        message: String,
    },
    SessionDisconnected {
        reason: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MobileFileTransferAck {
    pub filename: String,
    pub ok: bool,
    pub saved_path: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MobileRemoteFileEntry {
    pub name: String,
    pub size: u64,
    pub modified_ms: i64,
}

impl From<RemoteFileEntry> for MobileRemoteFileEntry {
    fn from(e: RemoteFileEntry) -> Self {
        Self {
            name: e.name,
            size: e.size,
            modified_ms: e.modified_ms,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MobileFileBrowserRoot {
    pub label: String,
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MobileFileBrowserEntry {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    pub modified_ms: i64,
    pub readonly: bool,
}

impl From<RemoteBrowseEntry> for MobileFileBrowserEntry {
    fn from(e: RemoteBrowseEntry) -> Self {
        Self {
            name: e.name,
            is_dir: e.is_dir,
            size: e.size,
            modified_ms: e.modified_ms,
            readonly: e.readonly,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct MobileAnnotationPoint {
    pub x: i32,
    pub y: i32,
}

impl From<MobileAnnotationPoint> for AnnotationPoint {
    fn from(p: MobileAnnotationPoint) -> Self {
        Self { x: p.x, y: p.y }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MobileWalkFileEntry {
    pub relative_path: String,
    pub size: u64,
    pub modified_ms: i64,
}

impl From<RemoteWalkFileEntry> for MobileWalkFileEntry {
    fn from(e: RemoteWalkFileEntry) -> Self {
        Self {
            relative_path: e.relative_path,
            size: e.size,
            modified_ms: e.modified_ms,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MobileChunkedTransferResult {
    pub transfer_id: u64,
    pub bytes_transferred: u64,
    pub total_bytes: u64,
    pub saved_path: Option<String>,
    pub sha256_hex: Option<String>,
    pub resumed_from_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MobileFileBrowserResponse {
    pub ok: bool,
    pub allowed: bool,
    pub roots: Vec<MobileFileBrowserRoot>,
    pub current_path: Option<String>,
    pub parent_path: Option<String>,
    pub entries: Vec<MobileFileBrowserEntry>,
    pub walk_files: Vec<MobileWalkFileEntry>,
    pub walk_empty_dirs: Vec<String>,
    pub next_cursor: Option<u32>,
    pub truncated: bool,
    pub message: Option<String>,
    pub error: Option<String>,
}

impl From<FileBrowserResponsePayload> for MobileFileBrowserResponse {
    fn from(r: FileBrowserResponsePayload) -> Self {
        Self {
            ok: r.ok,
            allowed: r.allowed,
            roots: r
                .roots
                .into_iter()
                .map(|rt| MobileFileBrowserRoot {
                    label: rt.label,
                    path: rt.path,
                })
                .collect(),
            current_path: r.current_path,
            parent_path: r.parent_path,
            entries: r.entries.into_iter().map(Into::into).collect(),
            walk_files: r.walk_files.into_iter().map(Into::into).collect(),
            walk_empty_dirs: r.walk_empty_dirs,
            next_cursor: r.next_cursor,
            truncated: r.truncated,
            message: r.message,
            error: r.error,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct MobileDisplayModeEntry {
    pub width: u32,
    pub height: u32,
    pub refresh_hz: u32,
}

impl From<DisplayModeEntry> for MobileDisplayModeEntry {
    fn from(e: DisplayModeEntry) -> Self {
        Self {
            width: e.width,
            height: e.height,
            refresh_hz: e.refresh_hz,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MobileDisplayModeResponse {
    pub ok: bool,
    pub monitor_index: u32,
    pub current_mode: Option<MobileDisplayModeEntry>,
    pub current_dpi_scale_pct: Option<u32>,
    pub supported_modes: Vec<MobileDisplayModeEntry>,
    pub modified: bool,
    pub awaiting_confirm: bool,
    pub error: Option<String>,
}

impl From<DisplayModeResponsePayload> for MobileDisplayModeResponse {
    fn from(r: DisplayModeResponsePayload) -> Self {
        Self {
            ok: r.ok,
            monitor_index: r.monitor_index,
            current_mode: r.current_mode.map(Into::into),
            current_dpi_scale_pct: r.current_dpi_scale_pct,
            supported_modes: r.supported_modes.into_iter().map(Into::into).collect(),
            modified: r.modified,
            awaiting_confirm: r.awaiting_confirm,
            error: r.error,
        }
    }
}

// ============================================================================
// Discovery, Pairing URIs, SSH Probe, WoL, Backup & i18n
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum MobileDiscoverySource {
    Lan,
    Tailscale,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MobileDiscoveredHost {
    pub source: MobileDiscoverySource,
    pub name: String,
    pub hostname: String,
    pub ip: String,
    pub port: u16,
    pub host_version: Option<String>,
    pub cert_fp_prefix: Option<String>,
    pub quic_enabled: bool,
    pub online: bool,
    pub host_ready: bool,
}

impl From<DiscoveredHost> for MobileDiscoveredHost {
    fn from(h: DiscoveredHost) -> Self {
        Self {
            source: match h.source {
                DiscoverySource::Lan => MobileDiscoverySource::Lan,
                DiscoverySource::Tailscale => MobileDiscoverySource::Tailscale,
            },
            name: h.name,
            hostname: h.hostname,
            ip: h.ip,
            port: h.port,
            host_version: h.host_version,
            cert_fp_prefix: h.cert_fp_prefix,
            quic_enabled: h.quic_enabled,
            online: h.online,
            host_ready: h.host_ready,
        }
    }
}

#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct MobilePairingUri {
    pub host: String,
    pub port: u16,
    pub name: Option<String>,
    pub token: Option<String>,
    pub fingerprint: Option<String>,
    pub role: Option<MobileTokenRole>,
    pub expires_at_unix: Option<i64>,
}

impl std::fmt::Debug for MobilePairingUri {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MobilePairingUri")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("name", &self.name)
            .field("token", &self.token.as_ref().map(|_| "[REDACTED]"))
            .field("fingerprint", &self.fingerprint)
            .field("role", &self.role)
            .field("expires_at_unix", &self.expires_at_unix)
            .finish()
    }
}

impl From<PairingUri> for MobilePairingUri {
    fn from(u: PairingUri) -> Self {
        Self {
            host: u.host,
            port: u.port,
            name: u.name,
            token: u.token,
            fingerprint: u.fingerprint,
            role: u.role.map(Into::into),
            expires_at_unix: u.expires_at_unix,
        }
    }
}

#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct MobileCompanionPairingUri {
    pub host: String,
    pub port: u16,
    pub fingerprint: String,
    pub token: String,
    pub name: Option<String>,
    pub device: Option<String>,
    pub version: u8,
    pub tunnel_ssh: bool,
}

impl std::fmt::Debug for MobileCompanionPairingUri {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MobileCompanionPairingUri")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("fingerprint", &self.fingerprint)
            .field("token", &"[REDACTED]")
            .field("name", &self.name)
            .field("device", &self.device)
            .field("version", &self.version)
            .field("tunnel_ssh", &self.tunnel_ssh)
            .finish()
    }
}

impl From<CompanionPairingUri> for MobileCompanionPairingUri {
    fn from(u: CompanionPairingUri) -> Self {
        Self {
            host: u.host,
            port: u.port,
            fingerprint: u.fingerprint,
            token: u.token,
            name: u.name,
            device: u.device,
            version: u.version,
            tunnel_ssh: u.tunnel_ssh,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum MobileVersyxUri {
    Host { uri: MobilePairingUri },
    CompanionBridge { uri: MobileCompanionPairingUri },
}

impl From<VersyxPairingUri> for MobileVersyxUri {
    fn from(v: VersyxPairingUri) -> Self {
        match v {
            VersyxPairingUri::Host(u) => Self::Host { uri: u.into() },
            VersyxPairingUri::Companion(u) => Self::CompanionBridge { uri: u.into() },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MobileSshHostKeyProbe {
    pub jump_host: String,
    pub jump_port: u16,
    pub algorithm: String,
    pub fingerprint_sha256: String,
}

impl From<SshHostKeyProbe> for MobileSshHostKeyProbe {
    fn from(p: SshHostKeyProbe) -> Self {
        Self {
            jump_host: p.jump_host,
            jump_port: p.jump_port,
            algorithm: p.algorithm,
            fingerprint_sha256: p.fingerprint_sha256,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MobileWolResult {
    pub mac_address: String,
    pub broadcast_targets: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MobileLocaleInfo {
    pub bcp47: String,
    pub native_name: String,
    pub english_name: String,
    pub localized_name: String,
    pub picker_label: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MobileKeyValueArg {
    pub key: String,
    pub value: String,
}

#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct MobileBackupPreview {
    pub created_at: String,
    pub app_version: String,
    pub hosts_count: u32,
    pub hosts_with_secrets: u32,
    pub playbooks_count: u32,
    pub includes_host_secrets: bool,
    pub host_names: Vec<String>,
    pub hosts_json: String,
}

impl std::fmt::Debug for MobileBackupPreview {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MobileBackupPreview")
            .field("created_at", &self.created_at)
            .field("app_version", &self.app_version)
            .field("hosts_count", &self.hosts_count)
            .field("hosts_with_secrets", &self.hosts_with_secrets)
            .field("playbooks_count", &self.playbooks_count)
            .field("includes_host_secrets", &self.includes_host_secrets)
            .field("host_names", &self.host_names)
            .field("hosts_json", &"[REDACTED]")
            .finish()
    }
}

// ============================================================================
// Full .vxdbackup Import/Export Parity, Key Deck & Reachability Probing
// ============================================================================

/// Custom Key Deck / Mobile Shortcut Bar chord button (1:1 compatible with desktop `KeyDeckEntry`).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MobileShortcutButton {
    pub id: String,
    pub label: String,
    pub keys: Vec<String>,
    pub description: Option<String>,
}

impl From<KeyDeckEntry> for MobileShortcutButton {
    fn from(e: KeyDeckEntry) -> Self {
        Self {
            id: e.id,
            label: e.label,
            keys: e.keys,
            description: e.description,
        }
    }
}

impl From<MobileShortcutButton> for KeyDeckEntry {
    fn from(b: MobileShortcutButton) -> Self {
        Self {
            id: b.id,
            label: b.label,
            keys: b.keys,
            description: b.description,
        }
    }
}

/// Full portable target host entry imported from or exported into a `.vxdbackup` archive.
/// Secret fields (`password`, `ssh_tunnel`) are strictly redacted in `Debug`.
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct MobileBackupHostEntry {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub protocol: MobileProtocol,
    pub hostname: String,
    pub port: u16,
    pub username: Option<String>,
    pub password: Option<String>,
    pub domain: Option<String>,
    pub rdp_security: MobileRdpSecurity,
    pub ignore_cert: bool,
    pub pinned_cert_sha256: Option<String>,
    pub transport_mode: MobileTransportMode,
    pub mac_address: Option<String>,
    pub wol_broadcast: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub dpi: Option<u32>,
    pub enable_audio: bool,
    pub ssh_tunnel: Option<MobileSshTunnelConfig>,
    pub tags: Vec<String>,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
}

impl std::fmt::Debug for MobileBackupHostEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MobileBackupHostEntry")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("description", &self.description)
            .field("protocol", &self.protocol)
            .field("hostname", &self.hostname)
            .field("port", &self.port)
            .field("username", &self.username)
            .field("password", &self.password.as_ref().map(|_| "[REDACTED]"))
            .field("domain", &self.domain)
            .field("rdp_security", &self.rdp_security)
            .field("ignore_cert", &self.ignore_cert)
            .field("pinned_cert_sha256", &self.pinned_cert_sha256)
            .field("transport_mode", &self.transport_mode)
            .field("mac_address", &self.mac_address)
            .field("wol_broadcast", &self.wol_broadcast)
            .field("width", &self.width)
            .field("height", &self.height)
            .field("dpi", &self.dpi)
            .field("enable_audio", &self.enable_audio)
            .field("ssh_tunnel", &self.ssh_tunnel)
            .field("tags", &self.tags)
            .finish()
    }
}

impl MobileBackupHostEntry {
    pub fn from_core(h: HostConfig) -> Option<Self> {
        let protocol = MobileProtocol::from_core(h.protocol)?;
        Some(Self {
            id: h.id,
            name: h.name,
            description: h.description,
            protocol,
            hostname: h.hostname,
            port: h.port,
            username: h.username,
            password: h.password,
            domain: h.domain,
            rdp_security: h.security.map(Into::into).unwrap_or(MobileRdpSecurity::Any),
            ignore_cert: h.ignore_cert.unwrap_or(false),
            pinned_cert_sha256: h.pinned_cert_sha256,
            transport_mode: h
                .transport_mode
                .map(Into::into)
                .unwrap_or(MobileTransportMode::Auto),
            mac_address: h.mac_address,
            wol_broadcast: h.wol_broadcast,
            width: h.width,
            height: h.height,
            dpi: h.dpi,
            enable_audio: h.enable_audio.unwrap_or(true),
            ssh_tunnel: h.ssh_tunnel.map(Into::into),
            tags: h.tags.unwrap_or_default(),
            created_at: (!h.created_at.is_empty()).then_some(h.created_at),
            updated_at: (!h.updated_at.is_empty()).then_some(h.updated_at),
        })
    }

    pub fn to_core_host_config(&self) -> Result<HostConfig, MobileError> {
        let id = self.id.trim().to_string();
        if id == SANDBOX_HOST_ID || !is_valid_host_id(&id) {
            return Err(MobileError::invalid(format!(
                "Invalid or reserved host id \"{id}\" (must be 1..=64 ASCII alphanumeric, '-' or '_')."
            )));
        }
        let hostname = self.hostname.trim().to_string();
        if hostname.is_empty() {
            return Err(MobileError::invalid(format!(
                "Host \"{id}\" hostname cannot be empty."
            )));
        }
        let ssh_tunnel = match self.ssh_tunnel.clone() {
            Some(ssh) => Some(SshTunnelConfig::try_from(ssh)?),
            None => None,
        };
        let protocol = self.protocol.into_core();
        let port = if self.port == 0 {
            self.protocol.default_port()
        } else {
            self.port
        };
        let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        let name = {
            let trimmed = self.name.trim();
            if trimmed.is_empty() {
                hostname.clone()
            } else {
                trimmed.to_string()
            }
        };
        let tags = versyxdesk_core::types::sanitize_host_tags(Some(self.tags.clone()));
        Ok(HostConfig {
            id,
            name,
            description: self
                .description
                .clone()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
            protocol,
            hostname,
            port,
            username: self.username.clone().filter(|s| !s.is_empty()),
            password: self.password.clone().filter(|s| !s.is_empty()),
            domain: self.domain.clone().filter(|s| !s.is_empty()),
            security: Some(self.rdp_security.into()),
            ignore_cert: Some(self.ignore_cert),
            pinned_cert_sha256: self
                .pinned_cert_sha256
                .clone()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
            mac_address: self
                .mac_address
                .clone()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
            wol_broadcast: self
                .wol_broadcast
                .clone()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
            width: self.width.map(|w| w.clamp(320, 7680)),
            height: self.height.map(|h| h.clamp(240, 4320)),
            dpi: self.dpi.map(|d| d.clamp(72, 480)),
            resize_method: None,
            monitor_preset: None,
            enable_wallpaper: Some(true),
            enable_font_smoothing: Some(true),
            enable_desktop_composition: Some(true),
            enable_audio: Some(self.enable_audio),
            color_depth: Some(24),
            saved_regions: None,
            guardrails: None,
            key_deck: None,
            ssh_tunnel,
            transport_mode: if protocol == HostProtocol::Native {
                Some(self.transport_mode.into())
            } else {
                None
            },
            rdp_monitor_layout: None,
            rdp_drive_redirection: None,
            rdp_shared_dir: None,
            rdp_drive_read_only: None,
            tags,
            created_at: self
                .created_at
                .clone()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| now.clone()),
            updated_at: self
                .updated_at
                .clone()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(now),
        })
    }
}

/// Complete decrypted `.vxdbackup` import bundle returned by [`crate::decrypt_backup_archive`].
/// Strictly redacts decrypted host secrets in `Debug`.
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct MobileBackupImport {
    pub created_at: String,
    pub app_version: String,
    pub hosts_count: u32,
    pub hosts_with_secrets: u32,
    pub playbooks_count: u32,
    pub includes_host_secrets: bool,
    pub skipped_sandbox_hosts: u32,
    pub hosts: Vec<MobileBackupHostEntry>,
    pub key_deck: Vec<MobileShortcutButton>,
    pub ui_language: Option<String>,
}

impl std::fmt::Debug for MobileBackupImport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MobileBackupImport")
            .field("created_at", &self.created_at)
            .field("app_version", &self.app_version)
            .field("hosts_count", &self.hosts_count)
            .field("hosts_with_secrets", &self.hosts_with_secrets)
            .field("playbooks_count", &self.playbooks_count)
            .field("includes_host_secrets", &self.includes_host_secrets)
            .field("skipped_sandbox_hosts", &self.skipped_sandbox_hosts)
            .field("hosts", &format!("[{} hosts (secrets redacted)]", self.hosts.len()))
            .field("key_deck_count", &self.key_deck.len())
            .field("ui_language", &self.ui_language)
            .finish()
    }
}

/// Portable export payload passed to [`crate::create_encrypted_backup_archive`].
/// Companion Bridge tokens and AI provider credentials are intentionally excluded by design.
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct MobileBackupExportRequest {
    pub include_host_secrets: bool,
    pub hosts: Vec<MobileBackupHostEntry>,
    pub key_deck: Vec<MobileShortcutButton>,
    pub ui_language: Option<String>,
}

impl std::fmt::Debug for MobileBackupExportRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MobileBackupExportRequest")
            .field("include_host_secrets", &self.include_host_secrets)
            .field("hosts", &format!("[{} hosts (secrets redacted)]", self.hosts.len()))
            .field("key_deck_count", &self.key_deck.len())
            .field("ui_language", &self.ui_language)
            .finish()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum MobileHostReachabilityState {
    Unknown,
    Online,
    Sleeping,
    Offline,
}

impl From<HostReachabilityState> for MobileHostReachabilityState {
    fn from(s: HostReachabilityState) -> Self {
        match s {
            HostReachabilityState::Unknown => Self::Unknown,
            HostReachabilityState::Online => Self::Online,
            HostReachabilityState::Sleeping => Self::Sleeping,
            HostReachabilityState::Offline => Self::Offline,
        }
    }
}

/// Secret-free target descriptor for bounded Mission Control TCP reachability probing.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MobileReachabilityTarget {
    pub host_id: String,
    pub hostname: String,
    pub port: u16,
    pub has_wol_mac: bool,
    pub ssh_jump_host: Option<String>,
    pub ssh_jump_port: Option<u16>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MobileHostReachability {
    pub host_id: String,
    pub state: MobileHostReachabilityState,
    pub latency_ms: Option<u32>,
    pub checked_at_ms: i64,
}

impl From<HostReachabilityInfo> for MobileHostReachability {
    fn from(info: HostReachabilityInfo) -> Self {
        Self {
            host_id: info.host_id,
            state: info.state.into(),
            latency_ms: info.latency_ms.map(|ms| ms.min(u32::MAX as u64) as u32),
            checked_at_ms: info.checked_at_ms,
        }
    }
}
