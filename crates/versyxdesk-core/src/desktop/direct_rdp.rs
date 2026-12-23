use crate::desktop::audio::{
    AUDIO_SAMPLE_RATE, LinearStereoResampler, SessionAudioPacket, decode_pcm_bytes_to_f32,
    mix_to_stereo_f32,
};
use crate::desktop::direct_native::AudioSinkSlot;
use crate::desktop::ssh_tunnel::connect_host_transport;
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
    AudioPlaybackMode, ClientConnector, Config, ConnectorError, ConnectorErrorExt as _,
    ConnectorResult, Credentials, DesktopSize, Sequence, ServerName,
};
use ironrdp_pdu::ironrdp_core::{AsAny, WriteBuf, impl_as_any};
use ironrdp_displaycontrol::client::DisplayControlClient;
use ironrdp_dvc::{DrdynvcClient, DvcClientProcessor, DvcMessage, DvcProcessor};
use ironrdp_graphics::image_processing::PixelFormat;
use ironrdp_input::{Database as InputDatabase, MouseButton as RdpMouseButton, MousePosition, Operation, Scancode, WheelRotations};
use ironrdp_pdu::gcc::{ChannelName, ConnectionType, KeyboardType, RdpVersion};
use ironrdp_pdu::rdp::capability_sets::{MajorPlatformType, RailSupportLevel};
use ironrdp_pdu::rdp::client_info::{CompressionType, PerformanceFlags, TimezoneInfo};
use ironrdp_pdu::PduResult;
use ironrdp_rdpsnd::client::{Rdpsnd, RdpsndClientHandler, RdpsndDvc, RdpsndDvcState};
use ironrdp_rdpsnd::codec::AudioDecoder as RdpsndAudioDecoder;
use ironrdp_rdpsnd::pdu::{AudioFormat, PitchPdu, QualityMode, VolumePdu, WaveFormat};
use ironrdp_session::image::DecodedImage;
use ironrdp_session::{ActiveStageBuilder, ActiveStageOutput};
use ironrdp_svc::{CompressionCondition, SvcClientProcessor, SvcMessage, SvcProcessor};
use ironrdp_tls::CertificateValidation;
use ironrdp_tokio::{FramedWrite as _, NetworkClient, TokioFramed, single_sequence_step};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, watch};

const RDP_EVENT_CHANNEL_CAPACITY: usize = 4;
const RDP_FRAME_MIN_INTERVAL: Duration = Duration::from_millis(16);
const MAX_DRAIN_PDUS_PER_TICK: usize = 64;
const MAX_RDP_WIDTH: u16 = 7680;
const MAX_RDP_HEIGHT: u16 = 4320;
const MAX_RDP_CLIPBOARD_RAW_BYTES: usize = 2 * 1024 * 1024;
const MAX_RDP_CLIPBOARD_UTF8_BYTES: usize = 1024 * 1024;
/// Hard cap on any single incoming RDPSND wave payload (prevents OOM from malformed servers).
pub const MAX_RDP_AUDIO_WAVE_BYTES: usize = 256 * 1024;
/// Hard cap on reassembled RDPSND SVC/DVC channel messages (256 KiB wave + MS-RDPEA headers).
pub const MAX_RDP_AUDIO_CHANNEL_MSG_BYTES: usize = MAX_RDP_AUDIO_WAVE_BYTES + 1024;
/// Hard cap on decoded audio duration per wave PDU (1.0 s), preventing codec decompression and
/// 8 kHz -> 48 kHz upsampling CPU/memory amplification on untrusted RDP servers.
const MAX_RDP_AUDIO_BLOCK_SECS: u32 = 1;
/// Chunk size for pushing decoded 48 kHz stereo PCM into the shared audio jitter ring (40 ms = 1920 stereo frames).
const RDP_AUDIO_CHUNK_INTERLEAVED_SAMPLES: usize = (AUDIO_SAMPLE_RATE as usize * 40 / 1000) * 2;
/// Floor playback latency reported in RDPSND WaveConfirm PDUs so servers pace blocks smoothly.
const RDP_AUDIO_PLAYBACK_LATENCY: Duration = Duration::from_millis(40);
/// Upper bound on reported playback latency per confirmed wave block.
const RDP_AUDIO_MAX_REPORTED_LATENCY: Duration = Duration::from_millis(250);
/// Hard cap on output interleaved stereo `f32` samples at 48 kHz per wave PDU (`48_000 * 2` = 1.0 s stereo).
const MAX_RDP_AUDIO_RESAMPLED_SAMPLES: usize =
    (AUDIO_SAMPLE_RATE as usize) * (MAX_RDP_AUDIO_BLOCK_SECS as usize) * 2;
/// High-water mark above which handler scratch buffers shrink back to avoid retaining burst capacity.
const RDP_AUDIO_SCRATCH_SHRINK_CAP: usize = 32_768;

#[derive(Debug, Clone)]
pub enum DirectRdpEvent {
    Ready {
        width: u32,
        height: u32,
        name: String,
        audio_supported: bool,
        audio_allowed: bool,
    },
    Frame(Arc<RgbaFrame>),
    Resize {
        width: u32,
        height: u32,
    },
    Clipboard(String),
    AudioStatus {
        supported: bool,
        allowed: bool,
        active: bool,
        message: Option<String>,
    },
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
    shutdown_tx: watch::Sender<bool>,
    audio_channel_enabled: bool,
    audio_streaming: Arc<AtomicBool>,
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

    /// Toggles local decoding/playback of incoming RDPSND wave blocks in O(1) without tearing down
    /// the RDP virtual channel. Returns `false` if RDPSND was disabled in host settings at connect.
    pub fn set_audio_enabled(&self, enabled: bool) -> bool {
        let effective = enabled && self.audio_channel_enabled;
        self.audio_streaming.store(effective, Ordering::SeqCst);
        self.audio_channel_enabled
    }

    pub fn close(&self) {
        let _ = self.shutdown_tx.send(true);
        let _ = self.tx.send(RdpOutbound::Close);
    }
}

/// Maps an X11 keysym (as used by VersyxDesk) to a Windows AT keyboard scancode `(extended, code)`.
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
        0xFF7F => (true, 0x45),  // Num_Lock (extended E0 45 on Windows AT scancode set 1)
        0xFF61 => (true, 0x37),  // PrintScreen
        0xFF67 => (true, 0x5D),  // Menu / Apps
        0xFF13 => (true, 0x46),  // Pause / Break

        // Modifiers
        0xFFE1 => (false, 0x2A), // Shift_L
        0xFFE2 => (false, 0x36), // Shift_R
        0xFFE3 => (false, 0x1D), // Control_L
        0xFFE4 => (true, 0x1D),  // Control_R
        0xFFE9 => (false, 0x38), // Alt_L
        0xFFEA | 0xFE03 => (true, 0x38), // Alt_R / ISO_Level3_Shift (AltGr)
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

        // Function keys F1-F24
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
        0xFFCA => (false, 0x64), // F13
        0xFFCB => (false, 0x65), // F14
        0xFFCC => (false, 0x66), // F15
        0xFFCD => (false, 0x67), // F16
        0xFFCE => (false, 0x68), // F17
        0xFFCF => (false, 0x69), // F18
        0xFFD0 => (false, 0x6A), // F19
        0xFFD1 => (false, 0x6B), // F20
        0xFFD2 => (false, 0x6C), // F21
        0xFFD3 => (false, 0x6D), // F22
        0xFFD4 => (false, 0x6E), // F23
        0xFFD5 => (false, 0x76), // F24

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

        // Keypad navigation (NumLock off)
        0xFF95 => (false, 0x47), // KP_Home
        0xFF96 => (false, 0x4B), // KP_Left
        0xFF97 => (false, 0x48), // KP_Up
        0xFF98 => (false, 0x4D), // KP_Right
        0xFF99 => (false, 0x50), // KP_Down
        0xFF9A => (false, 0x49), // KP_Page_Up / KP_Prior
        0xFF9B => (false, 0x51), // KP_Page_Down / KP_Next
        0xFF9C => (false, 0x4F), // KP_End
        0xFF9D => (false, 0x4C), // KP_Begin
        0xFF9E => (false, 0x52), // KP_Insert
        0xFF9F => (false, 0x53), // KP_Delete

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

fn is_shortcut_modifier(keysym: u32) -> bool {
    matches!(
        keysym,
        0xFFE3 | 0xFFE4 | 0xFFE9 | 0xFFEA | 0xFE03 | 0xFFEB | 0xFFEC
    )
}

fn decode_windows_1252(bytes: &[u8]) -> String {
    const CP1252_EXTRA: [char; 32] = [
        '\u{20AC}', '\u{0081}', '\u{201A}', '\u{0192}', '\u{201E}', '\u{2026}', '\u{2020}',
        '\u{2021}', '\u{02C6}', '\u{2030}', '\u{0160}', '\u{2039}', '\u{0152}', '\u{008D}',
        '\u{017D}', '\u{008F}', '\u{0090}', '\u{2018}', '\u{2019}', '\u{201C}', '\u{201D}',
        '\u{2022}', '\u{2013}', '\u{2014}', '\u{02DC}', '\u{2122}', '\u{0161}', '\u{203A}',
        '\u{0153}', '\u{009D}', '\u{017E}', '\u{0178}',
    ];
    let mut out = String::with_capacity(bytes.len());
    for &b in bytes {
        if (0x80..=0x9F).contains(&b) {
            out.push(CP1252_EXTRA[(b - 0x80) as usize]);
        } else {
            out.push(b as char);
        }
    }
    out
}

fn encode_windows_1252(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len() + 1);
    for ch in text.chars() {
        let b = match ch {
            '\u{0000}'..='\u{007F}' | '\u{00A0}'..='\u{00FF}' => ch as u8,
            '\u{20AC}' => 0x80,
            '\u{201A}' => 0x82,
            '\u{0192}' => 0x83,
            '\u{201E}' => 0x84,
            '\u{2026}' => 0x85,
            '\u{2020}' => 0x86,
            '\u{2021}' => 0x87,
            '\u{02C6}' => 0x88,
            '\u{2030}' => 0x89,
            '\u{0160}' => 0x8A,
            '\u{2039}' => 0x8B,
            '\u{0152}' => 0x8C,
            '\u{017D}' => 0x8E,
            '\u{2018}' => 0x91,
            '\u{2019}' => 0x92,
            '\u{201C}' => 0x93,
            '\u{201D}' => 0x94,
            '\u{2022}' => 0x95,
            '\u{2013}' => 0x96,
            '\u{2014}' => 0x97,
            '\u{02DC}' => 0x98,
            '\u{2122}' => 0x99,
            '\u{0161}' => 0x9A,
            '\u{203A}' => 0x9B,
            '\u{0153}' => 0x9C,
            '\u{017E}' => 0x9E,
            '\u{0178}' => 0x9F,
            _ => b'?',
        };
        out.push(b);
    }
    out
}

async fn wait_shutdown(rx: &mut watch::Receiver<bool>) {
    loop {
        if *rx.borrow() {
            return;
        }
        if rx.changed().await.is_err() {
            return;
        }
    }
}

pub fn connect_direct_rdp(host: HostConfig) -> (DirectRdpHandle, mpsc::Receiver<DirectRdpEvent>) {
    connect_direct_rdp_with_audio(host, false, None)
}

pub fn connect_direct_rdp_with_audio(
    host: HostConfig,
    initial_audio: bool,
    audio_sink: Option<AudioSinkSlot>,
) -> (DirectRdpHandle, mpsc::Receiver<DirectRdpEvent>) {
    let (out_tx, out_rx) = mpsc::unbounded_channel::<RdpOutbound>();
    let (ev_tx, ev_rx) = mpsc::channel::<DirectRdpEvent>(RDP_EVENT_CHANNEL_CAPACITY);
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let audio_channel_enabled = host.enable_audio.unwrap_or(true);
    let audio_streaming = Arc::new(AtomicBool::new(initial_audio && audio_channel_enabled));
    let handle = DirectRdpHandle {
        tx: out_tx,
        shutdown_tx,
        audio_channel_enabled,
        audio_streaming: audio_streaming.clone(),
    };

    tokio::spawn(async move {
        if let Err(err) = run_rdp_session(
            host,
            out_rx,
            ev_tx.clone(),
            shutdown_rx,
            audio_channel_enabled,
            audio_streaming,
            audio_sink,
        )
        .await
        {
            let _ = ev_tx.send(DirectRdpEvent::Error(err)).await;
        }
        let _ = ev_tx.send(DirectRdpEvent::Closed).await;
    });

    (handle, ev_rx)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RdpAudioChannelKind {
    Dvc,
    Svc,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RdpAudioChannelState {
    Idle,
    Negotiated,
    Incompatible,
    Closed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RdpAudioStatusSnapshot {
    pub supported: bool,
    pub allowed: bool,
    pub active: bool,
    pub message: Option<String>,
}

/// Coalesced per-channel tracker keeping DVC (`AUDIO_PLAYBACK_DVC`) and static `rdpsnd` isolated
/// so an idle/closed secondary channel can never clobber an active negotiated audio channel.
#[derive(Debug)]
struct RdpAudioChannelTracker {
    audio_channel_enabled: bool,
    streaming_enabled: Arc<AtomicBool>,
    dvc: RdpAudioChannelState,
    svc: RdpAudioChannelState,
}

impl RdpAudioChannelTracker {
    fn new(audio_channel_enabled: bool, streaming_enabled: Arc<AtomicBool>) -> Self {
        Self {
            audio_channel_enabled,
            streaming_enabled,
            dvc: RdpAudioChannelState::Idle,
            svc: RdpAudioChannelState::Idle,
        }
    }

    fn set_channel_state(
        &mut self,
        channel: RdpAudioChannelKind,
        state: RdpAudioChannelState,
    ) -> RdpAudioStatusSnapshot {
        match channel {
            RdpAudioChannelKind::Dvc => self.dvc = state,
            RdpAudioChannelKind::Svc => self.svc = state,
        }
        self.snapshot()
    }

    fn snapshot(&self) -> RdpAudioStatusSnapshot {
        if !self.audio_channel_enabled {
            self.streaming_enabled.store(false, Ordering::SeqCst);
            return RdpAudioStatusSnapshot {
                supported: true,
                allowed: false,
                active: false,
                message: Some(
                    "Audio disabled in RDP host settings. Enable Audio in Edit Host and reconnect."
                        .into(),
                ),
            };
        }
        if self.dvc == RdpAudioChannelState::Negotiated
            || self.svc == RdpAudioChannelState::Negotiated
        {
            return RdpAudioStatusSnapshot {
                supported: true,
                allowed: true,
                active: true,
                message: None,
            };
        }
        if self.dvc == RdpAudioChannelState::Incompatible
            || self.svc == RdpAudioChannelState::Incompatible
        {
            // Keep `streaming_enabled` untouched here: incompatible channels cannot decode audio,
            // and preserving the user's intent allows a fallback channel (e.g. DVC Incompatible ->
            // static SVC Negotiated) to resume audio automatically without staying stuck muted.
            return RdpAudioStatusSnapshot {
                supported: false,
                allowed: false,
                active: false,
                message: Some("Remote RDP server offered no supported audio formats.".into()),
            };
        }
        RdpAudioStatusSnapshot {
            supported: true,
            allowed: true,
            active: false,
            message: None,
        }
    }
}

/// Bounded `SvcProcessor` wrapper enforcing `MAX_RDP_AUDIO_CHANNEL_MSG_BYTES` on static `rdpsnd`
/// wire reassembly before `ironrdp-rdpsnd` decodes any PDU.
#[derive(Debug)]
pub struct BoundedRdpsndSvc(Rdpsnd);

impl BoundedRdpsndSvc {
    pub fn new(inner: Rdpsnd) -> Self {
        Self(inner)
    }
}

impl_as_any!(BoundedRdpsndSvc);

impl SvcProcessor for BoundedRdpsndSvc {
    fn channel_name(&self) -> ChannelName {
        self.0.channel_name()
    }

    fn compression_condition(&self) -> CompressionCondition {
        self.0.compression_condition()
    }

    fn max_message_size(&self) -> Option<usize> {
        Some(MAX_RDP_AUDIO_CHANNEL_MSG_BYTES)
    }

    fn process(&mut self, payload: &[u8]) -> PduResult<Vec<SvcMessage>> {
        self.0.process(payload)
    }
}

impl SvcClientProcessor for BoundedRdpsndSvc {}

/// Bounded `DvcProcessor` wrapper enforcing `MAX_RDP_AUDIO_CHANNEL_MSG_BYTES` on `AUDIO_PLAYBACK_DVC`
/// and `AUDIO_PLAYBACK_LOSSY_DVC`, while tracking real DVC channel close events cleanly.
#[derive(Debug)]
pub struct BoundedRdpsndDvc {
    inner: RdpsndDvc,
    lossy: bool,
    tracker: Arc<Mutex<RdpAudioChannelTracker>>,
    status_tx: watch::Sender<Option<RdpAudioStatusSnapshot>>,
}

impl BoundedRdpsndDvc {
    fn new(
        inner: RdpsndDvc,
        lossy: bool,
        tracker: Arc<Mutex<RdpAudioChannelTracker>>,
        status_tx: watch::Sender<Option<RdpAudioStatusSnapshot>>,
    ) -> Self {
        Self {
            inner,
            lossy,
            tracker,
            status_tx,
        }
    }
}

impl_as_any!(BoundedRdpsndDvc);

impl DvcProcessor for BoundedRdpsndDvc {
    fn channel_name(&self) -> &str {
        self.inner.channel_name()
    }

    fn max_message_size(&self) -> Option<usize> {
        Some(MAX_RDP_AUDIO_CHANNEL_MSG_BYTES)
    }

    fn start(&mut self, channel_id: u32) -> PduResult<Vec<DvcMessage>> {
        self.inner.start(channel_id)
    }

    fn process(&mut self, channel_id: u32, payload: &[u8]) -> PduResult<Vec<DvcMessage>> {
        self.inner.process(channel_id, payload)
    }

    fn close(&mut self, channel_id: u32) {
        self.inner.close(channel_id);
        if !self.lossy
            && let Ok(mut guard) = self.tracker.lock()
        {
            let snap = guard.set_channel_state(RdpAudioChannelKind::Dvc, RdpAudioChannelState::Closed);
            self.status_tx.send_replace(Some(snap));
        }
    }
}

impl DvcClientProcessor for BoundedRdpsndDvc {}

/// Returns whether VersyxDesk can decode the given MS-RDPEA [`AudioFormat`] in pure Rust.
pub fn rdp_audio_format_supported(format: &AudioFormat) -> bool {
    if format.n_channels == 0
        || format.n_channels > 8
        || !(8_000..=192_000).contains(&format.n_samples_per_sec)
    {
        return false;
    }
    if format.format == WaveFormat::IEEE_FLOAT {
        return format.bits_per_sample == 32
            && format.n_block_align == format.n_channels.saturating_mul(4);
    }
    RdpsndAudioDecoder::supports(format)
}

/// Computes the maximum wire payload bytes allowed for one `MAX_RDP_AUDIO_BLOCK_SECS` (1.0 s)
/// wave block under `format`, bounding codec decompression and resampler work *before* decoding.
pub fn max_rdp_wave_input_bytes_for_format(format: &AudioFormat) -> usize {
    if !rdp_audio_format_supported(format) {
        return 0;
    }
    let max_frames = (format.n_samples_per_sec as usize)
        .saturating_mul(MAX_RDP_AUDIO_BLOCK_SECS as usize);
    let channels = usize::from(format.n_channels);
    let max_samples = max_frames.saturating_mul(channels);
    let raw_limit = match format.format {
        WaveFormat::PCM if format.bits_per_sample == 16 => max_samples.saturating_mul(2),
        WaveFormat::PCM if format.bits_per_sample == 8 => max_samples,
        WaveFormat::IEEE_FLOAT if format.bits_per_sample == 32 => max_samples.saturating_mul(4),
        WaveFormat::ALAW | WaveFormat::MULAW => max_samples,
        WaveFormat::GSM610 => {
            // GSM 6.10 encodes 320 mono samples per 65-byte block.
            let max_blocks = max_frames.div_ceil(320);
            max_blocks.saturating_mul(65)
        }
        WaveFormat::ADPCM | WaveFormat::DVI_ADPCM => {
            // 4-bit ADPCM expands at most ~2 samples per byte (minus per-block headers).
            let block_align = usize::from(format.n_block_align).max(1);
            let approx_bytes = max_samples.div_ceil(2).max(block_align);
            approx_bytes
                .div_ceil(block_align)
                .saturating_mul(block_align)
        }
        _ => 0,
    };
    raw_limit.min(MAX_RDP_AUDIO_WAVE_BYTES)
}

fn rdp_audio_format_priority(format: &AudioFormat) -> (u8, u8, u32, u8) {
    let (codec_rank, pcm_tiebreak) = match format.format {
        WaveFormat::PCM if format.bits_per_sample == 16 => (5, 2),
        WaveFormat::IEEE_FLOAT if format.bits_per_sample == 32 => (5, 1),
        WaveFormat::ADPCM | WaveFormat::DVI_ADPCM => (4, 0),
        WaveFormat::PCM if format.bits_per_sample == 8 => (3, 0),
        WaveFormat::ALAW | WaveFormat::MULAW => (2, 0),
        WaveFormat::GSM610 => (1, 0),
        _ => (0, 0),
    };
    let channel_rank = match format.n_channels {
        2 => 2,
        1 => 1,
        _ => 0,
    };
    let rate_rank = match format.n_samples_per_sec {
        48_000 => 6,
        44_100 => 5,
        96_000 | 192_000 => 4,
        32_000 => 3,
        22_050 => 2,
        r => u32::from(r >= 16_000),
    };
    (codec_rank, channel_rank, rate_rank, pcm_tiebreak)
}

/// Filters and ranks server-offered RDPSND formats so the highest-fidelity mutually supported
/// pure-Rust decodable format is preferred first.
pub fn select_rdp_audio_formats(server_formats: &[AudioFormat]) -> Vec<AudioFormat> {
    let mut supported: Vec<AudioFormat> = server_formats
        .iter()
        .filter(|fmt| rdp_audio_format_supported(fmt))
        .cloned()
        .collect();
    supported.sort_by_key(|a| std::cmp::Reverse(rdp_audio_format_priority(a)));
    let mut deduped: Vec<AudioFormat> = Vec::with_capacity(supported.len());
    for fmt in supported {
        if !deduped.iter().any(|existing| existing == &fmt) {
            deduped.push(fmt);
        }
    }
    deduped
}

/// Default PCM wave formats advertised if `get_formats()` is queried outside `choose_formats()`.
pub fn default_rdp_audio_formats() -> Vec<AudioFormat> {
    let make_pcm16 = |rate: u32, channels: u16| {
        let block_align = channels * 2;
        AudioFormat {
            format: WaveFormat::PCM,
            n_channels: channels,
            n_samples_per_sec: rate,
            n_avg_bytes_per_sec: rate * u32::from(block_align),
            n_block_align: block_align,
            bits_per_sample: 16,
            data: None,
        }
    };
    vec![
        make_pcm16(48_000, 2),
        make_pcm16(44_100, 2),
        make_pcm16(22_050, 2),
        make_pcm16(48_000, 1),
        make_pcm16(44_100, 1),
    ]
}

#[derive(Debug)]
enum ActiveRdpAudioDecoder {
    IronRdp(RdpsndAudioDecoder),
    IeeeFloat32,
}

/// Pure-Rust `ironrdp-rdpsnd` playback handler decoding negotiated RDP audio wave blocks directly
/// into 48 kHz interleaved stereo `f32` PCM and forwarding them to VersyxDesk's shared audio sink.
pub struct VersyxRdpsndHandler {
    channel: RdpAudioChannelKind,
    fallback_formats: Vec<AudioFormat>,
    sink: AudioSinkSlot,
    streaming_enabled: Arc<AtomicBool>,
    seq: Arc<AtomicU32>,
    tracker: Arc<Mutex<RdpAudioChannelTracker>>,
    status_tx: watch::Sender<Option<RdpAudioStatusSnapshot>>,
    active_decoder: Option<(AudioFormat, ActiveRdpAudioDecoder)>,
    resampler: Option<(u32, LinearStereoResampler)>,
    pcm_i16: Vec<i16>,
    pcm_f32: Vec<f32>,
    stereo_f32: Vec<f32>,
    resampled_f32: Vec<f32>,
    muted_gap: bool,
    last_block_latency: Duration,
}

impl std::fmt::Debug for VersyxRdpsndHandler {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VersyxRdpsndHandler")
            .field("channel", &self.channel)
            .field("formats", &self.fallback_formats.len())
            .field(
                "streaming_enabled",
                &self.streaming_enabled.load(Ordering::Relaxed),
            )
            .finish_non_exhaustive()
    }
}

impl VersyxRdpsndHandler {
    fn new(
        channel: RdpAudioChannelKind,
        sink: AudioSinkSlot,
        streaming_enabled: Arc<AtomicBool>,
        seq: Arc<AtomicU32>,
        tracker: Arc<Mutex<RdpAudioChannelTracker>>,
        status_tx: watch::Sender<Option<RdpAudioStatusSnapshot>>,
    ) -> Self {
        Self {
            channel,
            fallback_formats: default_rdp_audio_formats(),
            sink,
            streaming_enabled,
            seq,
            tracker,
            status_tx,
            active_decoder: None,
            resampler: None,
            pcm_i16: Vec::with_capacity(4096),
            pcm_f32: Vec::with_capacity(4096),
            stereo_f32: Vec::with_capacity(4096),
            resampled_f32: Vec::with_capacity(4096),
            muted_gap: false,
            last_block_latency: RDP_AUDIO_PLAYBACK_LATENCY,
        }
    }

    /// Public constructor for unit & integration tests verifying RDPSND wave decoding and status tracking.
    pub fn for_test(
        sink: AudioSinkSlot,
        streaming_enabled: Arc<AtomicBool>,
    ) -> (Self, watch::Receiver<Option<RdpAudioStatusSnapshot>>) {
        let tracker = Arc::new(Mutex::new(RdpAudioChannelTracker::new(
            true,
            streaming_enabled.clone(),
        )));
        let (status_tx, status_rx) = watch::channel(None);
        let handler = Self::new(
            RdpAudioChannelKind::Dvc,
            sink,
            streaming_enabled,
            Arc::new(AtomicU32::new(1)),
            tracker,
            status_tx,
        );
        (handler, status_rx)
    }

    /// Public constructor creating a linked `(DVC, SVC)` handler pair sharing one channel tracker
    /// for unit testing dual-channel isolation without a live RDP socket.
    pub fn for_dual_channel_test(
        sink: AudioSinkSlot,
        streaming_enabled: Arc<AtomicBool>,
    ) -> (Self, Self, watch::Receiver<Option<RdpAudioStatusSnapshot>>) {
        let tracker = Arc::new(Mutex::new(RdpAudioChannelTracker::new(
            true,
            streaming_enabled.clone(),
        )));
        let (status_tx, status_rx) = watch::channel(None);
        let seq = Arc::new(AtomicU32::new(1));
        let dvc = Self::new(
            RdpAudioChannelKind::Dvc,
            sink.clone(),
            streaming_enabled.clone(),
            seq.clone(),
            tracker.clone(),
            status_tx.clone(),
        );
        let svc = Self::new(
            RdpAudioChannelKind::Svc,
            sink,
            streaming_enabled,
            seq,
            tracker,
            status_tx,
        );
        (dvc, svc, status_rx)
    }

    /// Public helper constructing bounded `(DVC reliable, DVC lossy, SVC)` channels backed by one
    /// shared channel tracker for integration tests (wire limits, DVC close, fallback recovery).
    pub fn build_bounded_test_channels(
        sink: AudioSinkSlot,
        streaming_enabled: Arc<AtomicBool>,
    ) -> (
        BoundedRdpsndDvc,
        BoundedRdpsndDvc,
        BoundedRdpsndSvc,
        watch::Receiver<Option<RdpAudioStatusSnapshot>>,
    ) {
        let tracker = Arc::new(Mutex::new(RdpAudioChannelTracker::new(
            true,
            streaming_enabled.clone(),
        )));
        let (status_tx, status_rx) = watch::channel(None);
        let seq = Arc::new(AtomicU32::new(1));
        let dvc_h = Self::new(
            RdpAudioChannelKind::Dvc,
            sink.clone(),
            streaming_enabled.clone(),
            seq.clone(),
            tracker.clone(),
            status_tx.clone(),
        );
        let svc_h = Self::new(
            RdpAudioChannelKind::Svc,
            sink,
            streaming_enabled,
            seq,
            tracker.clone(),
            status_tx.clone(),
        );
        let dvc_state = RdpsndDvcState::new(Box::new(dvc_h)).with_quality_mode(QualityMode::High);
        let dvc_reliable = BoundedRdpsndDvc::new(
            dvc_state.channel(),
            false,
            tracker.clone(),
            status_tx.clone(),
        );
        let dvc_lossy = BoundedRdpsndDvc::new(dvc_state.lossy_channel(), true, tracker, status_tx);
        let svc = BoundedRdpsndSvc::new(
            Rdpsnd::new(Box::new(svc_h)).with_quality_mode(QualityMode::High),
        );
        (dvc_reliable, dvc_lossy, svc, status_rx)
    }

    fn shrink_scratch_if_bloated(&mut self) {
        if self.pcm_i16.capacity() > RDP_AUDIO_SCRATCH_SHRINK_CAP {
            self.pcm_i16.clear();
            self.pcm_i16.shrink_to(RDP_AUDIO_SCRATCH_SHRINK_CAP);
        }
        if self.pcm_f32.capacity() > RDP_AUDIO_SCRATCH_SHRINK_CAP {
            self.pcm_f32.clear();
            self.pcm_f32.shrink_to(RDP_AUDIO_SCRATCH_SHRINK_CAP);
        }
        if self.stereo_f32.capacity() > RDP_AUDIO_SCRATCH_SHRINK_CAP {
            self.stereo_f32.clear();
            self.stereo_f32.shrink_to(RDP_AUDIO_SCRATCH_SHRINK_CAP);
        }
        if self.resampled_f32.capacity() > RDP_AUDIO_SCRATCH_SHRINK_CAP {
            self.resampled_f32.clear();
            self.resampled_f32.shrink_to(RDP_AUDIO_SCRATCH_SHRINK_CAP);
        }
    }
}

impl RdpsndClientHandler for VersyxRdpsndHandler {
    fn get_formats(&self) -> &[AudioFormat] {
        &self.fallback_formats
    }

    fn choose_formats(&self, server_formats: &[AudioFormat]) -> Vec<AudioFormat> {
        let chosen = select_rdp_audio_formats(server_formats);
        let next_state = if chosen.is_empty() {
            RdpAudioChannelState::Incompatible
        } else {
            RdpAudioChannelState::Negotiated
        };
        if let Ok(mut guard) = self.tracker.lock() {
            let snap = guard.set_channel_state(self.channel, next_state);
            self.status_tx.send_replace(Some(snap));
        }
        chosen
    }

    fn wave(&mut self, format: &AudioFormat, _ts: u32, data: Cow<'_, [u8]>) {
        // Reset reported block latency up front so any early return (dropped/oversized/malformed
        // block or muted session) never leaks a stale latency value into `playback_latency()`.
        self.last_block_latency = Duration::ZERO;
        if data.is_empty() || !rdp_audio_format_supported(format) {
            return;
        }
        let max_input_bytes = max_rdp_wave_input_bytes_for_format(format);
        if max_input_bytes == 0 || data.len() > max_input_bytes {
            tracing::debug!(
                bytes = data.len(),
                max_input_bytes,
                "Dropping oversized RDPSND wave block"
            );
            return;
        }
        // Ensure a negotiated channel state is published if a server starts streaming waves.
        if let Ok(mut guard) = self.tracker.lock() {
            let cur = match self.channel {
                RdpAudioChannelKind::Dvc => guard.dvc,
                RdpAudioChannelKind::Svc => guard.svc,
            };
            if cur != RdpAudioChannelState::Negotiated {
                let snap = guard.set_channel_state(self.channel, RdpAudioChannelState::Negotiated);
                self.status_tx.send_replace(Some(snap));
            }
        }
        // Muted or background session: drop in O(1) while marking `muted_gap` so stateful codecs
        // (GSM 6.10) and resampler phase reset cleanly on unmute.
        if !self.streaming_enabled.load(Ordering::Acquire) {
            self.muted_gap = true;
            self.last_block_latency = Duration::ZERO;
            return;
        }
        if self.muted_gap {
            self.muted_gap = false;
            self.active_decoder = None;
            self.resampler = None;
        }

        let needs_new_decoder = self
            .active_decoder
            .as_ref()
            .is_none_or(|(prev_fmt, _)| prev_fmt != format);
        if needs_new_decoder {
            let dec = if format.format == WaveFormat::IEEE_FLOAT {
                ActiveRdpAudioDecoder::IeeeFloat32
            } else {
                match RdpsndAudioDecoder::new(format) {
                    Ok(d) => ActiveRdpAudioDecoder::IronRdp(d),
                    Err(err) => {
                        tracing::debug!("Failed initializing RDPSND decoder for {format:?}: {err}");
                        return;
                    }
                }
            };
            self.active_decoder = Some((format.clone(), dec));
        }

        let max_src_samples = (format.n_samples_per_sec as usize)
            .saturating_mul(MAX_RDP_AUDIO_BLOCK_SECS as usize)
            .saturating_mul(usize::from(format.n_channels));

        self.pcm_f32.clear();
        match self.active_decoder.as_mut().map(|(_, d)| d) {
            Some(ActiveRdpAudioDecoder::IeeeFloat32) => {
                if decode_pcm_bytes_to_f32(&data, 32, true, &mut self.pcm_f32).is_err() {
                    self.active_decoder = None;
                    self.resampler = None;
                    return;
                }
                if self.pcm_f32.len() > max_src_samples {
                    let align = usize::from(format.n_channels).max(1);
                    self.pcm_f32.truncate((max_src_samples / align) * align);
                }
            }
            Some(ActiveRdpAudioDecoder::IronRdp(decoder)) => {
                self.pcm_i16.clear();
                if let Err(err) = decoder.decode(&data, &mut self.pcm_i16) {
                    tracing::debug!("Dropping malformed RDPSND wave block: {err}");
                    self.active_decoder = None;
                    self.resampler = None;
                    self.shrink_scratch_if_bloated();
                    return;
                }
                if self.pcm_i16.len() > max_src_samples {
                    let align = usize::from(format.n_channels).max(1);
                    self.pcm_i16.truncate((max_src_samples / align) * align);
                }
                self.pcm_f32.reserve(self.pcm_i16.len());
                for &s in &self.pcm_i16 {
                    self.pcm_f32.push((f32::from(s) / 32768.0).clamp(-1.0, 1.0));
                }
            }
            None => return,
        }

        if self.pcm_f32.is_empty() {
            return;
        }

        mix_to_stereo_f32(
            &self.pcm_f32,
            usize::from(format.n_channels),
            &mut self.stereo_f32,
        );
        if self.stereo_f32.len() < 2 {
            return;
        }

        let src_rate = format.n_samples_per_sec;
        let output_stereo: &[f32] = if src_rate == AUDIO_SAMPLE_RATE {
            // Reset any prior non-48k resampler so switching 44.1k -> 48k -> 44.1k starts clean.
            self.resampler = None;
            let cap = (self.stereo_f32.len().min(MAX_RDP_AUDIO_RESAMPLED_SAMPLES)) & !1;
            &self.stereo_f32[..cap]
        } else {
            let needs_new_resampler = self
                .resampler
                .as_ref()
                .is_none_or(|(prev_rate, _)| *prev_rate != src_rate);
            if needs_new_resampler {
                self.resampler = Some((
                    src_rate,
                    LinearStereoResampler::new(src_rate, AUDIO_SAMPLE_RATE),
                ));
            }
            self.resampled_f32.clear();
            if let Some((_, ref mut resampler)) = self.resampler {
                resampler.process_append(&self.stereo_f32, &mut self.resampled_f32);
            }
            if self.resampled_f32.len() > MAX_RDP_AUDIO_RESAMPLED_SAMPLES {
                let cap = MAX_RDP_AUDIO_RESAMPLED_SAMPLES & !1;
                self.resampled_f32.truncate(cap);
            }
            &self.resampled_f32
        };

        let usable = output_stereo.len() & !1;
        if usable == 0 {
            return;
        }

        let block_ms = ((usable / 2) as u64).saturating_mul(1000) / u64::from(AUDIO_SAMPLE_RATE);
        self.last_block_latency = Duration::from_millis(block_ms)
            .clamp(RDP_AUDIO_PLAYBACK_LATENCY, RDP_AUDIO_MAX_REPORTED_LATENCY);

        // Forward silent RDPSND wave blocks too (when streaming_enabled is true) so quiet pauses
        // inside continuous media never starve `AudioJitterRing` into repeated re-priming clicks!
        for chunk in output_stereo[..usable].chunks(RDP_AUDIO_CHUNK_INTERLEAVED_SAMPLES) {
            let chunk_usable = chunk.len() & !1;
            if chunk_usable == 0 {
                continue;
            }
            let seq = self.seq.fetch_add(1, Ordering::Relaxed);
            self.sink.try_push(SessionAudioPacket::PcmStereo48k {
                seq,
                samples: Arc::from(&chunk[..chunk_usable]),
            });
        }

        self.shrink_scratch_if_bloated();
    }

    fn playback_latency(&self) -> Duration {
        if self.streaming_enabled.load(Ordering::Relaxed) {
            let queued = Duration::from_millis(u64::from(self.sink.queued_latency_ms()));
            self.last_block_latency
                .saturating_add(queued)
                .min(RDP_AUDIO_MAX_REPORTED_LATENCY)
        } else {
            Duration::ZERO
        }
    }

    fn set_volume(&mut self, _volume: VolumePdu) {}

    fn set_pitch(&mut self, _pitch: PitchPdu) {}

    fn close(&mut self) {
        // MS-RDPEA sends SNDC_CLOSE between individual sound clips as well as on teardown.
        // Reset stateful codecs & resampler so the next sound starts click-free without marking
        // the negotiated audio channel itself unavailable (real DVC teardown is tracked in
        // `BoundedRdpsndDvc::close`).
        self.active_decoder = None;
        self.resampler = None;
        self.muted_gap = false;
        self.last_block_latency = RDP_AUDIO_PLAYBACK_LATENCY;
        self.shrink_scratch_if_bloated();
    }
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
    Ready,
    AdvertiseLocal,
    InitiatePaste(ClipboardFormatId),
    RespondFormatData(ClipboardFormatId),
    EmitRemoteClipboard(String),
}

#[derive(Debug)]
struct AgentCliprdrBackend {
    cmd_tx: mpsc::UnboundedSender<ClipCmd>,
    pending_requested_formats: VecDeque<ClipboardFormatId>,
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

    fn on_ready(&mut self) {
        let _ = self.cmd_tx.send(ClipCmd::Ready);
    }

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
            if self.pending_requested_formats.len() >= 64 {
                self.pending_requested_formats.pop_front();
            }
            self.pending_requested_formats.push_back(fmt);
            let _ = self.cmd_tx.send(ClipCmd::InitiatePaste(fmt));
        }
    }

    fn on_format_data_request(&mut self, request: FormatDataRequest) {
        let _ = self.cmd_tx.send(ClipCmd::RespondFormatData(request.format));
    }

    fn on_format_data_response(&mut self, response: FormatDataResponse<'_>) {
        // Always pop FIFO format entry first so error responses never misalign subsequent pastes!
        let requested_fmt = self.pending_requested_formats.pop_front();
        if response.is_error() {
            return;
        }
        let raw = response.data();
        if raw.is_empty() {
            return;
        }
        let capped_raw = if raw.len() > MAX_RDP_CLIPBOARD_RAW_BYTES {
            &raw[..MAX_RDP_CLIPBOARD_RAW_BYTES]
        } else {
            raw
        };
        let mut text = match requested_fmt {
            Some(ClipboardFormatId::CF_TEXT) => {
                let end = capped_raw
                    .iter()
                    .position(|&b| b == 0)
                    .unwrap_or(capped_raw.len());
                decode_windows_1252(&capped_raw[..end]).replace("\r\n", "\n")
            }
            _ => {
                // CF_UNICODETEXT (UTF-16LE with null terminator)
                let u16s: Vec<u16> = capped_raw
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|c| u16::from_le_bytes(*c))
                    .take_while(|&u| u != 0)
                    .collect();
                String::from_utf16_lossy(&u16s).replace("\r\n", "\n")
            }
        };
        if text.len() > MAX_RDP_CLIPBOARD_UTF8_BYTES {
            let mut end = MAX_RDP_CLIPBOARD_UTF8_BYTES;
            while end > 0 && !text.is_char_boundary(end) {
                end -= 1;
            }
            text.truncate(end);
        }
        let _ = self.cmd_tx.send(ClipCmd::EmitRemoteClipboard(text));
    }

    fn on_file_contents_request(&mut self, _request: FileContentsRequest) {}
    fn on_file_contents_response(&mut self, _response: FileContentsResponse<'_>) {}
    fn on_lock(&mut self, _data_id: LockDataId) {}
    fn on_unlock(&mut self, _data_id: LockDataId) {}
}

fn build_rdp_config(host: &HostConfig) -> Result<Config, String> {
    let width = host.width.unwrap_or(1920).clamp(320, 4096) as u16;
    let height = host.height.unwrap_or(1080).clamp(240, 4096) as u16;
    let (enable_tls, enable_credssp, enable_standard_rdp_security) =
        match host.security.unwrap_or(RdpSecurity::Any) {
            RdpSecurity::Any => (true, true, false),
            RdpSecurity::Nla => (false, true, false),
            RdpSecurity::Tls => (true, false, false),
            RdpSecurity::Rdp => {
                return Err(
                    "Legacy Standard RDP security (non-TLS RC4) is not supported by the native Direct RDP engine. Change the host security setting to Any, NLA, or TLS."
                        .to_string(),
                );
            }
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

    let enable_audio = host.enable_audio.unwrap_or(true);
    #[allow(deprecated)]
    Ok(Config {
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
        client_name: "VersyxDesk".to_string(),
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
        enable_audio_playback: enable_audio,
        enable_audio_capture: false,
        audio_playback_mode: Some(if enable_audio {
            AudioPlaybackMode::Client
        } else {
            AudioPlaybackMode::Disabled
        }),
        performance_flags: perf,
        license_cache: None,
        timezone_info: TimezoneInfo::default(),
        compression_type: Some(CompressionType::Rdp61),
        enable_server_pointer: true,
        pointer_software_rendering: true,
        multitransport_flags: None,
        support_dyn_vc_gfx_protocol: false,
        rdp_version: RdpVersion::V5_PLUS,
    })
}

async fn run_rdp_session(
    host: HostConfig,
    mut out_rx: mpsc::UnboundedReceiver<RdpOutbound>,
    ev_tx: mpsc::Sender<DirectRdpEvent>,
    mut shutdown_rx: watch::Receiver<bool>,
    audio_channel_enabled: bool,
    audio_streaming: Arc<AtomicBool>,
    audio_sink: Option<AudioSinkSlot>,
) -> Result<(), String> {
    let config = build_rdp_config(&host)?;
    let addr = format!("{}:{}", host.hostname, host.port);
    tracing::info!("Direct RDP connecting to {addr}...");

    let (clip_cmd_tx, mut clip_cmd_rx) = mpsc::unbounded_channel::<ClipCmd>();
    let (audio_status_tx, mut audio_status_rx) =
        watch::channel::<Option<RdpAudioStatusSnapshot>>(None);
    let audio_tracker = Arc::new(Mutex::new(RdpAudioChannelTracker::new(
        audio_channel_enabled,
        audio_streaming.clone(),
    )));
    let local_clipboard = Arc::new(Mutex::new(String::new()));
    let clip_backend = AgentCliprdrBackend {
        cmd_tx: clip_cmd_tx,
        pending_requested_formats: VecDeque::new(),
    };

    let cert_validation = if host.ignore_cert.unwrap_or(true) {
        CertificateValidation::DangerouslyAcceptInvalidCertificate
    } else {
        CertificateValidation::Strict
    };

    let rdpsnd_sink = audio_sink.unwrap_or_default();
    let rdpsnd_seq = Arc::new(AtomicU32::new(1));
    let rdpsnd_clock_origin = Instant::now();

    let handshake_fut = async {
        let transport_timeout = if host.ssh_tunnel.as_ref().is_some_and(|s| s.enabled) {
            Duration::from_secs(15)
        } else {
            Duration::from_secs(10)
        };
        let transport = connect_host_transport(&host, transport_timeout)
            .await
            .map_err(|e| format!("Failed to connect to RDP host {addr}: {e}"))?;
        let client_addr = transport.local_addr_or_loopback();

        let mut drdynvc = DrdynvcClient::new()
            .with_max_transport_message_size(MAX_RDP_AUDIO_CHANNEL_MSG_BYTES + 4096)
            .with_dynamic_channel(DisplayControlClient::new(|_| Ok(Vec::new())));
        if audio_channel_enabled {
            let dvc_handler = VersyxRdpsndHandler::new(
                RdpAudioChannelKind::Dvc,
                rdpsnd_sink.clone(),
                audio_streaming.clone(),
                rdpsnd_seq.clone(),
                audio_tracker.clone(),
                audio_status_tx.clone(),
            );
            let dvc_state = RdpsndDvcState::new(Box::new(dvc_handler))
                .with_quality_mode(QualityMode::High)
                .with_clock(Box::new(move || rdpsnd_clock_origin.elapsed()));
            drdynvc = drdynvc
                .with_dynamic_channel(BoundedRdpsndDvc::new(
                    dvc_state.channel(),
                    false,
                    audio_tracker.clone(),
                    audio_status_tx.clone(),
                ))
                .with_dynamic_channel(BoundedRdpsndDvc::new(
                    dvc_state.lossy_channel(),
                    true,
                    audio_tracker.clone(),
                    audio_status_tx.clone(),
                ));
        }

        let mut connector = ClientConnector::new(config, client_addr)
            .with_static_channel(drdynvc)
            .with_static_channel(CliprdrClient::new(Box::new(clip_backend)));
        if audio_channel_enabled {
            let svc_handler = VersyxRdpsndHandler::new(
                RdpAudioChannelKind::Svc,
                rdpsnd_sink.clone(),
                audio_streaming.clone(),
                rdpsnd_seq.clone(),
                audio_tracker.clone(),
                audio_status_tx.clone(),
            );
            connector = connector.with_static_channel(BoundedRdpsndSvc::new(
                Rdpsnd::new(Box::new(svc_handler))
                    .with_quality_mode(QualityMode::High)
                    .with_clock(Box::new(move || rdpsnd_clock_origin.elapsed())),
            ));
        }

        let mut framed = TokioFramed::new(transport);
        let should_upgrade = ironrdp_tokio::connect_begin(&mut framed, &mut connector)
            .await
            .map_err(|e| format!("RDP negotiation failed: {e}"))?;

        let (raw_stream, leftover) = framed.into_inner();
        if !leftover.is_empty() {
            return Err(format!(
                "RDP protocol error: unexpected {} leftover bytes before TLS upgrade",
                leftover.len()
            ));
        }

        let (tls_stream, tls_cert) = ironrdp_tls::upgrade_with_certificate_validation(
            raw_stream,
            &host.hostname,
            cert_validation,
        )
        .await
        .map_err(|e| format!("RDP TLS handshake failed: {e}"))?;

        let server_public_key = ironrdp_tls::extract_tls_server_public_key(&tls_cert)
            .ok_or_else(|| {
                "Failed to extract RDP TLS server public key from certificate".to_string()
            })?;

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

        Ok::<_, String>((tls_framed, conn_res))
    };

    let (mut tls_framed, conn_res) = tokio::select! {
        res = tokio::time::timeout(Duration::from_secs(25), handshake_fut) => {
            match res {
                Ok(inner) => inner?,
                Err(_) => return Err(format!("Timed out during RDP handshake with {addr}")),
            }
        }
        _ = wait_shutdown(&mut shutdown_rx) => return Ok(()),
    };

    let mut width = conn_res.desktop_size.width;
    let mut height = conn_res.desktop_size.height;
    if width == 0 || height == 0 || width > MAX_RDP_WIDTH || height > MAX_RDP_HEIGHT {
        return Err(format!(
            "RDP server reported out-of-range desktop dimensions ({width}x{height})"
        ));
    }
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
    let mut held_shortcut_mods: HashSet<u32> = HashSet::new();
    let mut active_unicode_keys: HashMap<u32, char> = HashMap::new();
    let mut cliprdr_ready = false;
    let mut pending_local_clipboard = false;
    let mut frame_seq: u64 = 0;
    let mut frame_dirty = false;
    let mut last_frame_sent = tokio::time::Instant::now() - RDP_FRAME_MIN_INTERVAL;
    let flush_timer = tokio::time::sleep(Duration::from_secs(3600));
    tokio::pin!(flush_timer);
    let mut flush_timer_armed = false;

    if ev_tx
        .send(DirectRdpEvent::Ready {
            width: u32::from(width),
            height: u32::from(height),
            name: host.name.clone(),
            audio_supported: true,
            audio_allowed: audio_channel_enabled,
        })
        .await
        .is_err()
    {
        return Ok(());
    }

    let mut write_buf = WriteBuf::new();

    'session: loop {
        // Flush coalesced frame snapshot at <= 60Hz (immediate if >= 16ms elapsed, else arm timer).
        // Use try_reserve so a momentarily full event channel never stalls RDP PDU/input processing.
        if frame_dirty {
            let elapsed = last_frame_sent.elapsed();
            if elapsed >= RDP_FRAME_MIN_INTERVAL {
                match ev_tx.try_reserve() {
                    Ok(permit) => {
                        frame_dirty = false;
                        flush_timer_armed = false;
                        frame_seq += 1;
                        last_frame_sent = tokio::time::Instant::now();
                        let frame = Arc::new(RgbaFrame {
                            width: u32::from(image.width()),
                            height: u32::from(image.height()),
                            data: Arc::new(image.data().to_vec()),
                            seq: frame_seq,
                        });
                        permit.send(DirectRdpEvent::Frame(frame));
                    }
                    Err(mpsc::error::TrySendError::Closed(_)) => break 'session,
                    Err(mpsc::error::TrySendError::Full(_)) => {
                        // Retry on next tick without blocking input/shutdown
                        if !flush_timer_armed {
                            flush_timer
                                .as_mut()
                                .reset(tokio::time::Instant::now() + RDP_FRAME_MIN_INTERVAL);
                            flush_timer_armed = true;
                        }
                    }
                }
            } else if !flush_timer_armed {
                flush_timer
                    .as_mut()
                    .reset(last_frame_sent + RDP_FRAME_MIN_INTERVAL);
                flush_timer_armed = true;
            }
        }

        tokio::select! {
            _ = wait_shutdown(&mut shutdown_rx) => {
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

            _ = &mut flush_timer, if flush_timer_armed => {
                flush_timer_armed = false;
                // Loop top will immediately flush `frame_dirty` if set.
            }

            pdu_res = tls_framed.read_pdu() => {
                let first_pdu = match pdu_res {
                    Ok(pair) => pair,
                    Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => break 'session,
                    Err(e) => return Err(format!("RDP read error: {e}")),
                };

                let mut current_pdu = Some(first_pdu);
                let mut drained = 0usize;

                while let Some((action, payload)) = current_pdu.take() {
                    let outputs = active_stage
                        .process(&mut image, action, &payload, tls_framed.last_read_at())
                        .map_err(|e| format!("RDP active stage error: {e}"))?;

                    let mut deactivated = false;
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
                                frame_dirty = true;
                            }
                            ActiveStageOutput::DeactivateAll => {
                                tracing::info!("Direct RDP received DeactivateAll — running reactivation...");
                                let _ = input_db.release_all();
                                last_mouse_mask = 0;
                                held_shortcut_mods.clear();
                                active_unicode_keys.clear();

                                let mut seq = activation_factory.create();
                                let react_res = tokio::time::timeout(Duration::from_secs(20), async {
                                    while !seq.state().is_terminal() {
                                        single_sequence_step(&mut tls_framed, &mut seq, &mut write_buf)
                                            .await
                                            .map_err(|e| format!("RDP reactivation failed: {e}"))?;
                                    }
                                    Ok::<(), String>(())
                                })
                                .await;
                                match react_res {
                                    Ok(Ok(())) => {}
                                    Ok(Err(e)) => return Err(e),
                                    Err(_) => return Err("RDP reactivation timed out".to_string()),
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
                                    let ok = active_stage.reactivate(
                                        io_channel_id,
                                        user_channel_id,
                                        share_id,
                                        enable_server_pointer,
                                        pointer_software_rendering,
                                        static_channel_chunk_size,
                                    );
                                    if !ok {
                                        return Err(format!(
                                            "RDP reactivation failed: invalid static channel chunk size ({static_channel_chunk_size})"
                                        ));
                                    }
                                    if desktop_size.width != width || desktop_size.height != height {
                                        if desktop_size.width == 0
                                            || desktop_size.height == 0
                                            || desktop_size.width > MAX_RDP_WIDTH
                                            || desktop_size.height > MAX_RDP_HEIGHT
                                        {
                                            return Err(format!(
                                                "RDP reactivation reported out-of-range desktop dimensions ({}x{})",
                                                desktop_size.width, desktop_size.height
                                            ));
                                        }
                                        width = desktop_size.width;
                                        height = desktop_size.height;
                                        image = DecodedImage::new(PixelFormat::RgbA32, width, height);
                                        frame_dirty = true;
                                        if ev_tx
                                            .send(DirectRdpEvent::Resize {
                                                width: u32::from(width),
                                                height: u32::from(height),
                                            })
                                            .await
                                            .is_err()
                                        {
                                            break 'session;
                                        }
                                    }
                                }
                                deactivated = true;
                            }
                            ActiveStageOutput::Terminate(reason) => {
                                tracing::info!("Direct RDP terminated: {reason}");
                                break 'session;
                            }
                            _ => {}
                        }
                    }

                    drained += 1;
                    if deactivated || drained >= MAX_DRAIN_PDUS_PER_TICK {
                        break;
                    }

                    // Drain any additional complete PDUs already buffered in `tls_framed` without blocking on the socket
                    let has_complete_buffered = matches!(
                        ironrdp_pdu::find_size(tls_framed.peek()),
                        Ok(Some(info)) if tls_framed.peek().len() >= info.length
                    );
                    if has_complete_buffered {
                        match tls_framed.read_pdu().await {
                            Ok(pair) => current_pdu = Some(pair),
                            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                                break 'session;
                            }
                            Err(e) => return Err(format!("RDP buffered read error: {e}")),
                        }
                    }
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
                            for out in outputs {
                                match out {
                                    ActiveStageOutput::ResponseFrame(frame) if !frame.is_empty() => {
                                        if tls_framed.write_all(&frame).await.is_err() {
                                            break 'session;
                                        }
                                    }
                                    ActiveStageOutput::GraphicsUpdate(_) => {
                                        frame_dirty = true;
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }
                    RdpOutbound::Key { pressed, keysym } => {
                        let op = if is_shortcut_modifier(keysym) {
                            if pressed {
                                held_shortcut_mods.insert(keysym);
                            } else {
                                held_shortcut_mods.remove(&keysym);
                            }
                            keysym_to_rdp_scancode(keysym).map(|(ext, code)| {
                                let sc = Scancode::from_u8(ext, code);
                                if pressed {
                                    Operation::KeyPressed(sc)
                                } else {
                                    Operation::KeyReleased(sc)
                                }
                            })
                        } else if pressed {
                            // When NO Ctrl/Alt/Win modifier is held and the keysym is a printable character,
                            // send UnicodeKeyPressed so shifted symbols (!, @, A, +) and CapsLock states
                            // always type the exact intended character on any keyboard layout.
                            if held_shortcut_mods.is_empty()
                                && let Some(ch) = keysym_to_unicode_char(keysym)
                            {
                                active_unicode_keys.insert(keysym, ch);
                                Some(Operation::UnicodeKeyPressed(ch))
                            } else if let Some((ext, code)) = keysym_to_rdp_scancode(keysym) {
                                Some(Operation::KeyPressed(Scancode::from_u8(ext, code)))
                            } else if let Some(ch) = keysym_to_unicode_char(keysym) {
                                active_unicode_keys.insert(keysym, ch);
                                Some(Operation::UnicodeKeyPressed(ch))
                            } else {
                                None
                            }
                        } else if let Some(ch) = active_unicode_keys.remove(&keysym) {
                            Some(Operation::UnicodeKeyReleased(ch))
                        } else if let Some((ext, code)) = keysym_to_rdp_scancode(keysym) {
                            Some(Operation::KeyReleased(Scancode::from_u8(ext, code)))
                        } else {
                            keysym_to_unicode_char(keysym).map(Operation::UnicodeKeyReleased)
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
                        if cliprdr_ready {
                            pending_local_clipboard = false;
                            if let Some(cliprdr) = active_stage.get_svc_processor_mut::<CliprdrClient>() {
                                let formats = [
                                    ClipboardFormat::new(ClipboardFormatId::CF_UNICODETEXT),
                                    ClipboardFormat::new(ClipboardFormatId::CF_TEXT),
                                ];
                                if let Ok(msgs) = cliprdr.initiate_copy(&formats)
                                    && let Ok(frame) = active_stage.process_svc_processor_messages(msgs)
                                    && !frame.is_empty()
                                    && tls_framed.write_all(&frame).await.is_err()
                                {
                                    break 'session;
                                }
                            }
                        } else {
                            pending_local_clipboard = true;
                        }
                    }
                    RdpOutbound::Resize { width: req_w, height: req_h } => {
                        // MS-RDPEDISP requires even width >= 200 and height >= 200
                        let adj_w = req_w.clamp(200, 4096) & !1;
                        let adj_h = req_h.clamp(200, 4096);
                        if let Some(Ok(frame)) = active_stage.encode_resize(adj_w, adj_h, None, None)
                            && !frame.is_empty()
                            && tls_framed.write_all(&frame).await.is_err()
                        {
                            break 'session;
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
                    ClipCmd::Ready => {
                        cliprdr_ready = true;
                        if pending_local_clipboard {
                            pending_local_clipboard = false;
                            let has_text = local_clipboard
                                .lock()
                                .map(|s| !s.is_empty())
                                .unwrap_or(false);
                            if has_text
                                && let Some(cliprdr) = active_stage.get_svc_processor_mut::<CliprdrClient>()
                            {
                                let formats = [
                                    ClipboardFormat::new(ClipboardFormatId::CF_UNICODETEXT),
                                    ClipboardFormat::new(ClipboardFormatId::CF_TEXT),
                                ];
                                if let Ok(msgs) = cliprdr.initiate_copy(&formats)
                                    && let Ok(frame) = active_stage.process_svc_processor_messages(msgs)
                                    && !frame.is_empty()
                                    && tls_framed.write_all(&frame).await.is_err()
                                {
                                    break 'session;
                                }
                            }
                        }
                    }
                    ClipCmd::AdvertiseLocal => {
                        let has_text = local_clipboard
                            .lock()
                            .map(|s| !s.is_empty())
                            .unwrap_or(false);
                        if has_text {
                            pending_local_clipboard = false;
                        }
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
                            && tls_framed.write_all(&frame).await.is_err()
                        {
                            break 'session;
                        }
                    }
                    ClipCmd::InitiatePaste(fmt_id) => {
                        if let Some(cliprdr) = active_stage.get_svc_processor_mut::<CliprdrClient>()
                            && let Ok(msgs) = cliprdr.initiate_paste(fmt_id)
                            && let Ok(frame) = active_stage.process_svc_processor_messages(msgs)
                            && !frame.is_empty()
                            && tls_framed.write_all(&frame).await.is_err()
                        {
                            break 'session;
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
                            let mut bytes = encode_windows_1252(&crlf);
                            bytes.push(0);
                            OwnedFormatDataResponse::new_data(bytes)
                        } else {
                            OwnedFormatDataResponse::new_error()
                        };
                        if let Some(cliprdr) = active_stage.get_svc_processor_mut::<CliprdrClient>()
                            && let Ok(msgs) = cliprdr.submit_format_data(response)
                            && let Ok(frame) = active_stage.process_svc_processor_messages(msgs)
                            && !frame.is_empty()
                            && tls_framed.write_all(&frame).await.is_err()
                        {
                            break 'session;
                        }
                    }
                    ClipCmd::EmitRemoteClipboard(text) => {
                        if ev_tx.send(DirectRdpEvent::Clipboard(text)).await.is_err() {
                            break 'session;
                        }
                    }
                }
            }

            Ok(()) = audio_status_rx.changed() => {
                let maybe_snap = audio_status_rx.borrow_and_update().clone();
                if let Some(snap) = maybe_snap {
                    let ev = DirectRdpEvent::AudioStatus {
                        supported: snap.supported,
                        allowed: snap.allowed,
                        active: snap.active,
                        message: snap.message,
                    };
                    if ev_tx.send(ev).await.is_err() {
                        break 'session;
                    }
                }
            }
        }
    }

    Ok(())
}
