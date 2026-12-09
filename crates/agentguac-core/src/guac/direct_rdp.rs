use crate::types::{HostConfig, RdpSecurity, RgbaFrame};
use ironrdp_cliprdr::backend::CliprdrBackend;
use ironrdp_cliprdr::pdu::{
    ClipboardFormat, ClipboardFormatId, ClipboardGeneralCapabilityFlags, FileContentsRequest,
    FileContentsResponse, FormatDataRequest, FormatDataResponse, LockDataId,
    OwnedFormatDataResponse,
};
use ironrdp_cliprdr::CliprdrClient;
use ironrdp_connector::connection_activation::ConnectionActivationState;
use ironrdp_connector::sspi::generator::NetworkRequest;
use ironrdp_connector::{
    ClientConnector, Config, ConnectorError, ConnectorErrorExt as _, ConnectorResult, Credentials,
    DesktopSize, Sequence, ServerName,
};
use ironrdp_pdu::ironrdp_core::{AsAny, WriteBuf};
use ironrdp_displaycontrol::client::DisplayControlClient;
use ironrdp_dvc::DrdynvcClient;
use ironrdp_graphics::image_processing::PixelFormat;
use ironrdp_input::{Database as InputDatabase, MouseButton as RdpMouseButton, MousePosition, Operation, Scancode, WheelRotations};
use ironrdp_pdu::gcc::{ConnectionType, KeyboardType};
use ironrdp_pdu::rdp::capability_sets::{MajorPlatformType, RailSupportLevel};
use ironrdp_pdu::rdp::client_info::{CompressionType, PerformanceFlags, TimezoneInfo};
use ironrdp_session::image::DecodedImage;
use ironrdp_session::{ActiveStageBuilder, ActiveStageOutput};
use ironrdp_tls::CertificateValidation;
use ironrdp_tokio::{FramedWrite as _, NetworkClient, TokioFramed, single_sequence_step};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::sync::mpsc;

#[derive(Debug, Clone)]
pub enum DirectRdpEvent {
    Ready {
        width: u32,
        height: u32,
        name: String,
    },
    Frame(Arc<RgbaFrame>),
    Resize {
        width: u32,
        height: u32,
    },
    Clipboard(String),
    Error(String),
    Closed,
}

#[derive(Debug)]
enum RdpOutbound {
    Mouse { x: u16, y: u16, mask: u32 },
    Key { pressed: bool, keysym: u32 },
    Clipboard(String),
    Resize { width: u32, height: u32 },
    Close,
}

#[derive(Clone)]
pub struct DirectRdpHandle {
    tx: mpsc::UnboundedSender<RdpOutbound>,
}

impl DirectRdpHandle {
    pub fn send_mouse(&self, x: i32, y: i32, mask: u32) {
        let _ = self.tx.send(RdpOutbound::Mouse {
            x: x.clamp(0, u16::MAX as i32) as u16,
            y: y.clamp(0, u16::MAX as i32) as u16,
            mask,
        });
    }

    pub fn send_key(&self, keysym: u32, pressed: bool) {
        let _ = self.tx.send(RdpOutbound::Key { pressed, keysym });
    }

    pub fn send_clipboard(&self, text: &str) {
        let _ = self.tx.send(RdpOutbound::Clipboard(text.to_string()));
    }

    pub fn send_resize(&self, width: u32, height: u32) {
        let _ = self.tx.send(RdpOutbound::Resize { width, height });
    }

    pub fn close(&self) {
        let _ = self.tx.send(RdpOutbound::Close);
    }
}

/// Maps an X11 keysym (as used by AgentGuac & Guacamole) to a Windows AT keyboard scancode `(extended, code)`.
pub fn keysym_to_rdp_scancode(keysym: u32) -> Option<(bool, u8)> {
    let res = match keysym {
        // Control / navigation / editing
        0xFF1B => (false, 0x01), // Escape
        0xFF08 => (false, 0x0E), // BackSpace
        0xFF09 | 0xFE20 => (false, 0x0F), // Tab / ISO_Left_Tab
        0xFF0D => (false, 0x1C), // Return
        0x0020 => (false, 0x39), // Space
        0xFFE5 => (false, 0x3A), // Caps_Lock
        0xFF14 => (false, 0x46), // Scroll_Lock
        0xFF7F => (false, 0x45), // Num_Lock
        0xFF61 => (true, 0x37),  // PrintScreen
        0xFF67 => (true, 0x5D),  // Menu / Apps

        // Modifiers
        0xFFE1 => (false, 0x2A), // Shift_L
        0xFFE2 => (false, 0x36), // Shift_R
        0xFFE3 => (false, 0x1D), // Control_L
        0xFFE4 => (true, 0x1D),  // Control_R
        0xFFE9 => (false, 0x38), // Alt_L
        0xFFEA => (true, 0x38),  // Alt_R / AltGr
        0xFFEB => (true, 0x5B),  // Super_L / Win_L
        0xFFEC => (true, 0x5C),  // Super_R / Win_R

        // Extended Navigation
        0xFF63 => (true, 0x52), // Insert
        0xFFFF => (true, 0x53), // Delete
        0xFF50 => (true, 0x47), // Home
        0xFF57 => (true, 0x4F), // End
        0xFF55 => (true, 0x49), // Page_Up
        0xFF56 => (true, 0x51), // Page_Down
        0xFF52 => (true, 0x48), // Up
        0xFF54 => (true, 0x50), // Down
        0xFF51 => (true, 0x4B), // Left
        0xFF53 => (true, 0x4D), // Right

        // Function keys F1-F12
        0xFFBE => (false, 0x3B), // F1
        0xFFBF => (false, 0x3C), // F2
        0xFFC0 => (false, 0x3D), // F3
        0xFFC1 => (false, 0x3E), // F4
        0xFFC2 => (false, 0x3F), // F5
        0xFFC3 => (false, 0x40), // F6
        0xFFC4 => (false, 0x41), // F7
        0xFFC5 => (false, 0x42), // F8
        0xFFC6 => (false, 0x43), // F9
        0xFFC7 => (false, 0x44), // F10
        0xFFC8 => (false, 0x57), // F11
        0xFFC9 => (false, 0x58), // F12

        // Digits & shifted number row (US QWERTY)
        0x0031 | 0x0021 => (false, 0x02), // 1 !
        0x0032 | 0x0040 => (false, 0x03), // 2 @
        0x0033 | 0x0023 => (false, 0x04), // 3 #
        0x0034 | 0x0024 => (false, 0x05), // 4 $
        0x0035 | 0x0025 => (false, 0x06), // 5 %
        0x0036 | 0x005E => (false, 0x07), // 6 ^
        0x0037 | 0x0026 => (false, 0x08), // 7 &
        0x0038 | 0x002A => (false, 0x09), // 8 *
        0x0039 | 0x0028 => (false, 0x0A), // 9 (
        0x0030 | 0x0029 => (false, 0x0B), // 0 )
        0x002D | 0x005F => (false, 0x0C), // - _
        0x003D | 0x002B => (false, 0x0D), // = +

        // Top row QWERTY
        0x0071 | 0x0051 => (false, 0x10), // q Q
        0x0077 | 0x0057 => (false, 0x11), // w W
        0x0065 | 0x0045 => (false, 0x12), // e E
        0x0072 | 0x0052 => (false, 0x13), // r R
        0x0074 | 0x0054 => (false, 0x14), // t T
        0x0079 | 0x0059 => (false, 0x15), // y Y
        0x0075 | 0x0055 => (false, 0x16), // u U
        0x0069 | 0x0049 => (false, 0x17), // i I
        0x006F | 0x004F => (false, 0x18), // o O
        0x0070 | 0x0050 => (false, 0x19), // p P
        0x005B | 0x007B => (false, 0x1A), // [ {
        0x005D | 0x007D => (false, 0x1B), // ] }

        // Home row ASDF
        0x0061 | 0x0041 => (false, 0x1E), // a A
        0x0073 | 0x0053 => (false, 0x1F), // s S
        0x0064 | 0x0044 => (false, 0x20), // d D
        0x0066 | 0x0046 => (false, 0x21), // f F
        0x0067 | 0x0047 => (false, 0x22), // g G
        0x0068 | 0x0048 => (false, 0x23), // h H
        0x006A | 0x004A => (false, 0x24), // j J
        0x006B | 0x004B => (false, 0x25), // k K
        0x006C | 0x004C => (false, 0x26), // l L
        0x003B | 0x003A => (false, 0x27), // ; :
        0x0027 | 0x0022 => (false, 0x28), // ' "
        0x0060 | 0x007E => (false, 0x29), // ` ~
        0x005C | 0x007C => (false, 0x2B), // \ |

        // Bottom row ZXCV
        0x007A | 0x005A => (false, 0x2C), // z Z
        0x0078 | 0x0058 => (false, 0x2D), // x X
        0x0063 | 0x0043 => (false, 0x2E), // c C
        0x0076 | 0x0056 => (false, 0x2F), // v V
        0x0062 | 0x0042 => (false, 0x30), // b B
        0x006E | 0x004E => (false, 0x31), // n N
        0x006D | 0x004D => (false, 0x32), // m M
        0x002C | 0x003C => (false, 0x33), // , <
        0x002E | 0x003E => (false, 0x34), // . >
        0x002F | 0x003F => (false, 0x35), // / ?

        // Keypad
        0xFF8D => (true, 0x1C),  // KP_Enter
        0xFFAF => (true, 0x35),  // KP_Divide
        0xFFAA => (false, 0x37), // KP_Multiply
        0xFFAD => (false, 0x4A), // KP_Subtract
        0xFFAB => (false, 0x4E), // KP_Add
        0xFFAE => (false, 0x53), // KP_Decimal
        0xFFB0 => (false, 0x52), // KP_0
        0xFFB1 => (false, 0x4F), // KP_1
        0xFFB2 => (false, 0x50), // KP_2
        0xFFB3 => (false, 0x51), // KP_3
        0xFFB4 => (false, 0x4B), // KP_4
        0xFFB5 => (false, 0x4C), // KP_5
        0xFFB6 => (false, 0x4D), // KP_6
        0xFFB7 => (false, 0x47), // KP_7
        0xFFB8 => (false, 0x48), // KP_8
        0xFFB9 => (false, 0x49), // KP_9

        _ => return None,
    };
    Some(res)
}

fn keysym_to_unicode_char(keysym: u32) -> Option<char> {
    if (0x0100_0000..=0x0110_FFFF).contains(&keysym) {
        char::from_u32(keysym - 0x0100_0000)
    } else if (0x0020..=0x00FF).contains(&keysym) {
        char::from_u32(keysym)
    } else {
        None
    }
}

pub fn connect_direct_rdp(host: HostConfig) -> (DirectRdpHandle, mpsc::UnboundedReceiver<DirectRdpEvent>) {
    let (out_tx, out_rx) = mpsc::unbounded_channel::<RdpOutbound>();
    let (ev_tx, ev_rx) = mpsc::unbounded_channel::<DirectRdpEvent>();
    let handle = DirectRdpHandle { tx: out_tx };

    tokio::spawn(async move {
        if let Err(err) = run_rdp_session(host, out_rx, ev_tx.clone()).await {
            let _ = ev_tx.send(DirectRdpEvent::Error(err));
        }
        let _ = ev_tx.send(DirectRdpEvent::Closed);
    });

    (handle, ev_rx)
}

struct NoopNetworkClient;

impl NetworkClient for NoopNetworkClient {
    fn send(
        &mut self,
        _network_request: &NetworkRequest,
    ) -> impl std::future::Future<Output = ConnectorResult<Vec<u8>>> {
        std::future::ready(Err(ConnectorError::general(
            "External KDC/Kerberos network proxy is not configured (NTLM CredSSP is used directly)",
        )))
    }
}

#[derive(Debug)]
enum ClipCmd {
    AdvertiseLocal,
    InitiatePaste(ClipboardFormatId),
    RespondFormatData(ClipboardFormatId),
}

#[derive(Debug)]
struct AgentCliprdrBackend {
    cmd_tx: mpsc::UnboundedSender<ClipCmd>,
    ev_tx: mpsc::UnboundedSender<DirectRdpEvent>,
    last_requested_format: Option<ClipboardFormatId>,
}

impl AsAny for AgentCliprdrBackend {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

impl CliprdrBackend for AgentCliprdrBackend {
    fn temporary_directory(&self) -> &str {
        ".cliprdr"
    }

    fn client_capabilities(&self) -> ClipboardGeneralCapabilityFlags {
        ClipboardGeneralCapabilityFlags::USE_LONG_FORMAT_NAMES
    }

    fn on_ready(&mut self) {}

    fn on_request_format_list(&mut self) {
        let _ = self.cmd_tx.send(ClipCmd::AdvertiseLocal);
    }

    fn on_process_negotiated_capabilities(&mut self, _capabilities: ClipboardGeneralCapabilityFlags) {}

    fn on_remote_copy(&mut self, available_formats: &[ClipboardFormat]) {
        let preferred = if available_formats
            .iter()
            .any(|f| f.id == ClipboardFormatId::CF_UNICODETEXT)
        {
            Some(ClipboardFormatId::CF_UNICODETEXT)
        } else if available_formats
            .iter()
            .any(|f| f.id == ClipboardFormatId::CF_TEXT)
        {
            Some(ClipboardFormatId::CF_TEXT)
        } else {
            None
        };
        if let Some(fmt) = preferred {
            self.last_requested_format = Some(fmt);
            let _ = self.cmd_tx.send(ClipCmd::InitiatePaste(fmt));
        }
    }

    fn on_format_data_request(&mut self, request: FormatDataRequest) {
        let _ = self.cmd_tx.send(ClipCmd::RespondFormatData(request.format));
    }

    fn on_format_data_response(&mut self, response: FormatDataResponse<'_>) {
        if response.is_error() {
            return;
        }
        let raw = response.data();
        if raw.is_empty() {
            return;
        }
        let text = match self.last_requested_format {
            Some(ClipboardFormatId::CF_TEXT) => {
                let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
                String::from_utf8_lossy(&raw[..end]).replace("\r\n", "\n")
            }
            _ => {
                // CF_UNICODETEXT (UTF-16LE with null terminator)
                let u16s: Vec<u16> = raw
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|c| u16::from_le_bytes(*c))
                    .take_while(|&u| u != 0)
                    .collect();
                String::from_utf16_lossy(&u16s).replace("\r\n", "\n")
            }
        };
        let _ = self.ev_tx.send(DirectRdpEvent::Clipboard(text));
    }

    fn on_file_contents_request(&mut self, _request: FileContentsRequest) {}
    fn on_file_contents_response(&mut self, _response: FileContentsResponse<'_>) {}
    fn on_lock(&mut self, _data_id: LockDataId) {}
    fn on_unlock(&mut self, _data_id: LockDataId) {}
}

fn build_rdp_config(host: &HostConfig) -> Config {
    let width = host.width.unwrap_or(1920).clamp(320, 4096) as u16;
    let height = host.height.unwrap_or(1080).clamp(240, 4096) as u16;
    let (enable_tls, enable_credssp, enable_standard_rdp_security) = match host.security.unwrap_or(RdpSecurity::Any) {
        RdpSecurity::Any => (true, true, false),
        RdpSecurity::Nla => (false, true, false),
        RdpSecurity::Tls => (true, false, false),
        RdpSecurity::Rdp => (true, false, true),
        RdpSecurity::Vmconnect => (true, true, false),
    };

    let username = host.username.clone().unwrap_or_default();
    let password = host.password.clone().unwrap_or_default();
    let domain = host
        .domain
        .clone()
        .filter(|d| !d.trim().is_empty());

    let mut perf = PerformanceFlags::default();
    if host.enable_wallpaper.unwrap_or(true) {
        perf.remove(PerformanceFlags::DISABLE_WALLPAPER);
    }
    if host.enable_font_smoothing.unwrap_or(true) {
        perf.insert(PerformanceFlags::ENABLE_FONT_SMOOTHING);
    }
    if host.enable_desktop_composition.unwrap_or(true) {
        perf.insert(PerformanceFlags::ENABLE_DESKTOP_COMPOSITION);
    }

    Config {
        desktop_size: DesktopSize { width, height },
        monitor_layout: None,
        desktop_scale_factor: 0,
        desktop_physical_size: None,
        desktop_orientation: None,
        device_scale_factor: None,
        monitor_extended_layout: None,
        relative_mouse_input: false,
        enable_tls,
        enable_credssp,
        enable_standard_rdp_security,
        credentials: Credentials::UsernamePassword {
            username: username.clone(),
            password,
        },
        domain,
        client_build: 19045,
        client_name: "AgentGuac".to_string(),
        keyboard_type: KeyboardType::IBM_ENHANCED,
        keyboard_subtype: 0,
        keyboard_functional_keys_count: 12,
        keyboard_layout: 0x0409, // US English
        connection_type: ConnectionType::Lan,
        ime_file_name: String::new(),
        bitmap: None,
        dig_product_id: String::new(),
        client_dir: "C:\\Windows\\System32\\mstscax.dll".to_string(),
        alternate_shell: String::new(),
        work_dir: String::new(),
        remote_application_mode: false,
        rail_support_level: RailSupportLevel::empty(),
        platform: MajorPlatformType::WINDOWS,
        hardware_id: None,
        request_data: None,
        autologon: !username.is_empty(),
        enable_audio_playback: false,
        enable_audio_capture: false,
        performance_flags: perf,
        license_cache: None,
        timezone_info: TimezoneInfo::default(),
        compression_type: Some(CompressionType::Rdp61),
        enable_server_pointer: true,
        pointer_software_rendering: true,
        multitransport_flags: None,
        support_dyn_vc_gfx_protocol: false,
    }
}

async fn run_rdp_session(
    host: HostConfig,
    mut out_rx: mpsc::UnboundedReceiver<RdpOutbound>,
    ev_tx: mpsc::UnboundedSender<DirectRdpEvent>,
) -> Result<(), String> {
    let addr = format!("{}:{}", host.hostname, host.port);
    tracing::info!("Direct RDP connecting to {addr}...");
    let tcp = tokio::time::timeout(Duration::from_secs(12), TcpStream::connect(&addr))
        .await
        .map_err(|_| format!("Timed out connecting to RDP host {addr}"))?
        .map_err(|e| format!("Failed to connect to RDP host {addr}: {e}"))?;
    let _ = tcp.set_nodelay(true);
    let client_addr = tcp
        .local_addr()
        .map_err(|e| format!("Failed to get local address: {e}"))?;

    let (clip_cmd_tx, mut clip_cmd_rx) = mpsc::unbounded_channel::<ClipCmd>();
    let local_clipboard = Arc::new(Mutex::new(String::new()));
    let clip_backend = AgentCliprdrBackend {
        cmd_tx: clip_cmd_tx,
        ev_tx: ev_tx.clone(),
        last_requested_format: None,
    };

    let config = build_rdp_config(&host);
    let mut connector = ClientConnector::new(config, client_addr)
        .with_static_channel(
            DrdynvcClient::new()
                .with_dynamic_channel(DisplayControlClient::new(|_| Ok(Vec::new()))),
        )
        .with_static_channel(CliprdrClient::new(Box::new(clip_backend)));

    let mut framed = TokioFramed::new(tcp);
    let should_upgrade = ironrdp_tokio::connect_begin(&mut framed, &mut connector)
        .await
        .map_err(|e| format!("RDP negotiation failed: {e}"))?;

    let raw_stream = framed.into_inner_no_leftover();
    let cert_validation = if host.ignore_cert.unwrap_or(true) {
        CertificateValidation::DangerouslyAcceptInvalidCertificate
    } else {
        CertificateValidation::Strict
    };

    let (tls_stream, tls_cert) = ironrdp_tls::upgrade_with_certificate_validation(
        raw_stream,
        &host.hostname,
        cert_validation,
    )
    .await
    .map_err(|e| format!("RDP TLS handshake failed: {e}"))?;

    let server_public_key = ironrdp_tls::extract_tls_server_public_key(&tls_cert)
        .ok_or_else(|| "Failed to extract RDP TLS server public key from certificate".to_string())?;

    let upgraded = ironrdp_tokio::mark_as_upgraded(should_upgrade, &mut connector);
    let mut tls_framed = TokioFramed::new(tls_stream);
    let mut net_client = NoopNetworkClient;

    let outcome = ironrdp_tokio::connect_finalize(
        upgraded,
        connector,
        &mut tls_framed,
        &mut net_client,
        ServerName::new(&host.hostname),
        server_public_key.to_vec(),
        None,
    )
    .await
    .map_err(|e| format!("RDP authentication/finalization failed: {e}"))?;

    let conn_res = outcome
        .into_connected()
        .map_err(|e| format!("RDP connection did not complete: {e}"))?;

    let mut width = conn_res.desktop_size.width;
    let mut height = conn_res.desktop_size.height;
    tracing::info!("Direct RDP connected to {addr}: {width}x{height}");

    let activation_factory = conn_res.activation_factory;
    let io_channel_id = conn_res.io_channel_id;
    let user_channel_id = conn_res.user_channel_id;

    let mut image = DecodedImage::new(PixelFormat::RgbA32, width, height);
    let mut active_stage = ActiveStageBuilder {
        static_channels: conn_res.static_channels,
        user_channel_id: conn_res.user_channel_id,
        io_channel_id: conn_res.io_channel_id,
        message_channel_id: conn_res.message_channel_id,
        share_id: conn_res.share_id,
        compression_type: conn_res.compression_type,
        enable_server_pointer: conn_res.enable_server_pointer,
        pointer_software_rendering: conn_res.pointer_software_rendering,
    }
    .build();

    let mut input_db = InputDatabase::new();
    let mut last_mouse_mask: u32 = 0;
    let mut frame_seq: u64 = 0;

    let _ = ev_tx.send(DirectRdpEvent::Ready {
        width: u32::from(width),
        height: u32::from(height),
        name: host.name.clone(),
    });

    let mut write_buf = WriteBuf::new();

    'session: loop {
        tokio::select! {
            pdu_res = tls_framed.read_pdu() => {
                let (action, payload) = match pdu_res {
                    Ok(pair) => pair,
                    Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => break 'session,
                    Err(e) => return Err(format!("RDP read error: {e}")),
                };

                let outputs = active_stage
                    .process(&mut image, action, &payload, tls_framed.last_read_at())
                    .map_err(|e| format!("RDP active stage error: {e}"))?;

                let mut dirty_graphics = false;
                for out in outputs {
                    match out {
                        ActiveStageOutput::ResponseFrame(frame) => {
                            if !frame.is_empty() {
                                tls_framed
                                    .write_all(&frame)
                                    .await
                                    .map_err(|e| format!("RDP write response error: {e}"))?;
                            }
                        }
                        ActiveStageOutput::GraphicsUpdate(_) => {
                            dirty_graphics = true;
                        }
                        ActiveStageOutput::DeactivateAll => {
                            tracing::info!("Direct RDP received DeactivateAll — running reactivation...");
                            let mut seq = activation_factory.create();
                            while !seq.state().is_terminal() {
                                single_sequence_step(&mut tls_framed, &mut seq, &mut write_buf)
                                    .await
                                    .map_err(|e| format!("RDP reactivation failed: {e}"))?;
                            }
                            if let ConnectionActivationState::Finalized {
                                desktop_size,
                                share_id,
                                static_channel_chunk_size,
                                enable_server_pointer,
                                pointer_software_rendering,
                                ..
                            } = seq.connection_activation_state()
                            {
                                active_stage.reactivate(
                                    io_channel_id,
                                    user_channel_id,
                                    share_id,
                                    enable_server_pointer,
                                    pointer_software_rendering,
                                    static_channel_chunk_size,
                                );
                                if desktop_size.width != width || desktop_size.height != height {
                                    width = desktop_size.width;
                                    height = desktop_size.height;
                                    image = DecodedImage::new(PixelFormat::RgbA32, width, height);
                                    let _ = ev_tx.send(DirectRdpEvent::Resize {
                                        width: u32::from(width),
                                        height: u32::from(height),
                                    });
                                }
                            }
                        }
                        ActiveStageOutput::Terminate(reason) => {
                            tracing::info!("Direct RDP terminated: {reason}");
                            break 'session;
                        }
                        _ => {}
                    }
                }

                if dirty_graphics {
                    frame_seq += 1;
                    let frame = Arc::new(RgbaFrame {
                        width: u32::from(image.width()),
                        height: u32::from(image.height()),
                        data: Arc::new(image.data().to_vec()),
                        seq: frame_seq,
                    });
                    let _ = ev_tx.send(DirectRdpEvent::Frame(frame));
                }
            }

            Some(cmd) = out_rx.recv() => {
                match cmd {
                    RdpOutbound::Mouse { x, y, mask } => {
                        let mut ops = Vec::with_capacity(4);
                        ops.push(Operation::MouseMove(MousePosition { x, y }));

                        // Left (bit 0 = 1), Middle (bit 1 = 2), Right (bit 2 = 4)
                        for (bit, btn) in [
                            (1u32, RdpMouseButton::Left),
                            (2u32, RdpMouseButton::Middle),
                            (4u32, RdpMouseButton::Right),
                        ] {
                            let was = (last_mouse_mask & bit) != 0;
                            let now = (mask & bit) != 0;
                            if now && !was {
                                ops.push(Operation::MouseButtonPressed(btn));
                            } else if !now && was {
                                ops.push(Operation::MouseButtonReleased(btn));
                            }
                        }
                        // Scroll up (bit 3 = 8), Scroll down (bit 4 = 16)
                        if (mask & 8) != 0 && (last_mouse_mask & 8) == 0 {
                            ops.push(Operation::WheelRotations(WheelRotations {
                                is_vertical: true,
                                rotation_units: 120,
                            }));
                        }
                        if (mask & 16) != 0 && (last_mouse_mask & 16) == 0 {
                            ops.push(Operation::WheelRotations(WheelRotations {
                                is_vertical: true,
                                rotation_units: -120,
                            }));
                        }
                        last_mouse_mask = mask;

                        let events = input_db.apply(ops);
                        if !events.is_empty()
                            && let Ok(outputs) = active_stage.process_fastpath_input(&mut image, &events)
                        {
                            let mut dirty = false;
                            for out in outputs {
                                match out {
                                    ActiveStageOutput::ResponseFrame(frame) if !frame.is_empty() => {
                                        if tls_framed.write_all(&frame).await.is_err() {
                                            break 'session;
                                        }
                                    }
                                    ActiveStageOutput::GraphicsUpdate(_) => dirty = true,
                                    _ => {}
                                }
                            }
                            if dirty {
                                frame_seq += 1;
                                let frame = Arc::new(RgbaFrame {
                                    width: u32::from(image.width()),
                                    height: u32::from(image.height()),
                                    data: Arc::new(image.data().to_vec()),
                                    seq: frame_seq,
                                });
                                let _ = ev_tx.send(DirectRdpEvent::Frame(frame));
                            }
                        }
                    }
                    RdpOutbound::Key { pressed, keysym } => {
                        let op = if let Some((ext, code)) = keysym_to_rdp_scancode(keysym) {
                            let sc = Scancode::from_u8(ext, code);
                            if pressed {
                                Some(Operation::KeyPressed(sc))
                            } else {
                                Some(Operation::KeyReleased(sc))
                            }
                        } else if let Some(ch) = keysym_to_unicode_char(keysym) {
                            if pressed {
                                Some(Operation::UnicodeKeyPressed(ch))
                            } else {
                                Some(Operation::UnicodeKeyReleased(ch))
                            }
                        } else {
                            None
                        };

                        if let Some(op) = op {
                            let events = input_db.apply([op]);
                            if !events.is_empty()
                                && let Ok(outputs) = active_stage.process_fastpath_input(&mut image, &events)
                            {
                                for out in outputs {
                                    if let ActiveStageOutput::ResponseFrame(frame) = out
                                        && !frame.is_empty()
                                        && tls_framed.write_all(&frame).await.is_err()
                                    {
                                        break 'session;
                                    }
                                }
                            }
                        }
                    }
                    RdpOutbound::Clipboard(text) => {
                        if let Ok(mut guard) = local_clipboard.lock() {
                            *guard = text;
                        }
                        if let Some(cliprdr) = active_stage.get_svc_processor_mut::<CliprdrClient>() {
                            let formats = [
                                ClipboardFormat::new(ClipboardFormatId::CF_UNICODETEXT),
                                ClipboardFormat::new(ClipboardFormatId::CF_TEXT),
                            ];
                            if let Ok(msgs) = cliprdr.initiate_copy(&formats)
                                && let Ok(frame) = active_stage.process_svc_processor_messages(msgs)
                                && !frame.is_empty()
                            {
                                let _ = tls_framed.write_all(&frame).await;
                            }
                        }
                    }
                    RdpOutbound::Resize { width: req_w, height: req_h } => {
                        // MS-RDPEDISP requires even width >= 200 and height >= 200
                        let adj_w = req_w.clamp(200, 4096) & !1;
                        let adj_h = req_h.clamp(200, 4096);
                        if let Some(Ok(frame)) = active_stage.encode_resize(adj_w, adj_h, None, None)
                            && !frame.is_empty()
                        {
                            let _ = tls_framed.write_all(&frame).await;
                        }
                    }
                    RdpOutbound::Close => {
                        if let Ok(outputs) = active_stage.graceful_shutdown() {
                            for out in outputs {
                                if let ActiveStageOutput::ResponseFrame(frame) = out
                                    && !frame.is_empty()
                                {
                                    let _ = tls_framed.write_all(&frame).await;
                                }
                            }
                        }
                        break 'session;
                    }
                }
            }

            Some(clip_cmd) = clip_cmd_rx.recv() => {
                match clip_cmd {
                    ClipCmd::AdvertiseLocal => {
                        let has_text = local_clipboard
                            .lock()
                            .map(|s| !s.is_empty())
                            .unwrap_or(false);
                        let formats: Vec<ClipboardFormat> = if has_text {
                            vec![
                                ClipboardFormat::new(ClipboardFormatId::CF_UNICODETEXT),
                                ClipboardFormat::new(ClipboardFormatId::CF_TEXT),
                            ]
                        } else {
                            Vec::new()
                        };
                        if let Some(cliprdr) = active_stage.get_svc_processor_mut::<CliprdrClient>()
                            && let Ok(msgs) = cliprdr.initiate_copy(&formats)
                            && let Ok(frame) = active_stage.process_svc_processor_messages(msgs)
                            && !frame.is_empty()
                        {
                            let _ = tls_framed.write_all(&frame).await;
                        }
                    }
                    ClipCmd::InitiatePaste(fmt_id) => {
                        if let Some(cliprdr) = active_stage.get_svc_processor_mut::<CliprdrClient>()
                            && let Ok(msgs) = cliprdr.initiate_paste(fmt_id)
                            && let Ok(frame) = active_stage.process_svc_processor_messages(msgs)
                            && !frame.is_empty()
                        {
                            let _ = tls_framed.write_all(&frame).await;
                        }
                    }
                    ClipCmd::RespondFormatData(fmt_id) => {
                        let text = local_clipboard
                            .lock()
                            .map(|s| s.clone())
                            .unwrap_or_default();
                        let crlf = text.replace("\r\n", "\n").replace('\n', "\r\n");
                        let response = if fmt_id == ClipboardFormatId::CF_UNICODETEXT {
                            let mut bytes = Vec::with_capacity((crlf.len() + 1) * 2);
                            for u in crlf.encode_utf16() {
                                bytes.extend_from_slice(&u.to_le_bytes());
                            }
                            bytes.extend_from_slice(&0u16.to_le_bytes());
                            OwnedFormatDataResponse::new_data(bytes)
                        } else if fmt_id == ClipboardFormatId::CF_TEXT {
                            let mut bytes = crlf.into_bytes();
                            bytes.push(0);
                            OwnedFormatDataResponse::new_data(bytes)
                        } else {
                            OwnedFormatDataResponse::new_error()
                        };
                        if let Some(cliprdr) = active_stage.get_svc_processor_mut::<CliprdrClient>()
                            && let Ok(msgs) = cliprdr.submit_format_data(response)
                            && let Ok(frame) = active_stage.process_svc_processor_messages(msgs)
                            && !frame.is_empty()
                        {
                            let _ = tls_framed.write_all(&frame).await;
                        }
                    }
                }
            }
        }
    }

    Ok(())
}
