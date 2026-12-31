use crate::desktop::audio::{
    AUDIO_SAMPLE_RATE, LinearStereoResampler, SessionAudioPacket, decode_pcm_bytes_to_f32,
    mix_to_stereo_f32,
};
use crate::desktop::clipboard_image::{
    MAX_CLIPBOARD_IMAGE_RGBA_BYTES, MAX_NATIVE_CLIPBOARD_IMAGE_BYTES, decode_dib_to_clipboard_png,
    decode_raw_png_to_clipboard_image, encode_clipboard_png_to_dib,
};
use crate::desktop::direct_native::AudioSinkSlot;
use crate::desktop::native_proto::{MAX_SUBSCRIBED_MONITORS, NativeClipboardImage};
use crate::desktop::rdp_drive::{
    BoundedRdpdrSvc, RDP_DRIVE_DEVICE_ID, RDP_DRIVE_SHARE_NAME, VersyxRdpdrBackend,
    display_rdp_shared_dir, resolve_and_prepare_rdp_shared_dir,
};
use crate::desktop::ssh_tunnel::connect_host_transport;
use crate::types::{
    ActiveTransportKind, HostConfig, MonitorInfo, RdpDriveActivityEntry, RdpMonitorLayoutPreset,
    RdpSecurity, RgbaFrame,
};
use ironrdp_cliprdr::backend::CliprdrBackend;
use ironrdp_cliprdr::pdu::{
    ClipboardFormat, ClipboardFormatId, ClipboardFormatName, ClipboardGeneralCapabilityFlags,
    FileContentsRequest, FileContentsResponse, FormatDataRequest, FormatDataResponse, LockDataId,
    OwnedFormatDataResponse,
};
use ironrdp_cliprdr::CliprdrClient;
use ironrdp_connector::connection_activation::ConnectionActivationState;
use ironrdp_connector::sspi::generator::NetworkRequest;
use ironrdp_connector::{
    AudioPlaybackMode, ClientConnector, Config, ConnectorError, ConnectorErrorExt as _,
    ConnectorResult, Credentials, DesktopSize, Sequence, ServerName,
};
use ironrdp_displaycontrol::client::DisplayControlClient;
use ironrdp_displaycontrol::pdu::{
    DisplayControlMonitorLayout, MonitorLayoutEntry, MonitorOrientation as DispMonitorOrientation,
};
use ironrdp_dvc::{DrdynvcClient, DvcClientProcessor, DvcMessage, DvcProcessor};
use ironrdp_graphics::image_processing::PixelFormat;
use ironrdp_input::{
    Database as InputDatabase, MouseButton as RdpMouseButton, MousePosition, Operation, Scancode,
    WheelRotations,
};
use ironrdp_pdu::gcc::{
    ChannelName, ChannelOptions, ClientMonitorData, ClientMonitorExtendedData, ConnectionType,
    ExtendedMonitorInfo, KeyboardType, Monitor as GccMonitor, MonitorFlags as GccMonitorFlags,
    MonitorOrientation as GccMonitorOrientation, RdpVersion,
};
use ironrdp_pdu::ironrdp_core::{AsAny, WriteBuf, impl_as_any};
use ironrdp_pdu::rdp::capability_sets::{MajorPlatformType, RailSupportLevel};
use ironrdp_pdu::rdp::client_info::{CompressionType, PerformanceFlags, TimezoneInfo};
use ironrdp_pdu::PduResult;
use ironrdp_rdpdr::Rdpdr;
use ironrdp_rdpsnd::client::{Rdpsnd, RdpsndClientHandler, RdpsndDvc, RdpsndDvcState};
use ironrdp_rdpsnd::codec::AudioDecoder as RdpsndAudioDecoder;
use ironrdp_rdpsnd::pdu::{AudioFormat, PitchPdu, QualityMode, VolumePdu, WaveFormat};
use ironrdp_session::image::DecodedImage;
use ironrdp_session::{ActiveStageBuilder, ActiveStageOutput};
use ironrdp_svc::{
    CompressionCondition, SvcClientProcessor, SvcMessage, SvcProcessor, SvcProcessorMessages,
};
use ironrdp_tls::CertificateValidation;
use ironrdp_tokio::{FramedWrite as _, NetworkClient, TokioFramed, single_sequence_step};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{Semaphore, mpsc, watch};

const RDP_EVENT_CHANNEL_CAPACITY: usize = 8;
const RDP_FRAME_MIN_INTERVAL: Duration = Duration::from_millis(16);
const MAX_DRAIN_PDUS_PER_TICK: usize = 64;
const MAX_RDP_WIDTH: u16 = 7680;
const MAX_RDP_HEIGHT: u16 = 4320;
const MAX_RDP_CLIPBOARD_RAW_BYTES: usize = 2 * 1024 * 1024;
const MAX_RDP_CLIPBOARD_UTF8_BYTES: usize = 1024 * 1024;
/// Hard cap on reassembled CLIPRDR SVC messages (64 MiB uncompressed 8K DIB + 1 MiB header headroom).
pub const MAX_RDP_CLIPRDR_MSG_BYTES: usize = MAX_CLIPBOARD_IMAGE_RGBA_BYTES + 1024 * 1024;
/// Registered private-range CLIPRDR format ID advertised for `"PNG"` image transfers.
const RDP_CLIP_FMT_PNG_ID: ClipboardFormatId = ClipboardFormatId(0xC100);
/// Maximum concurrent Direct RDP monitors (matches Versyx Native `MAX_SUBSCRIBED_MONITORS`).
pub const MAX_RDP_MONITORS: usize = MAX_SUBSCRIBED_MONITORS;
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
        monitors: Vec<MonitorInfo>,
        active_monitor: u32,
        multi_monitor_supported: bool,
        audio_supported: bool,
        audio_allowed: bool,
        clipboard_image_supported: bool,
        rdp_drive_enabled: bool,
        rdp_drive_read_only: bool,
        rdp_shared_dir: Option<String>,
        active_transport: ActiveTransportKind,
    },
    Frame(Arc<RgbaFrame>),
    MonitorFrame {
        monitor_index: u32,
        frame: Arc<RgbaFrame>,
    },
    MonitorsChanged {
        monitors: Vec<MonitorInfo>,
        active_monitor: u32,
        width: u32,
        height: u32,
    },
    Resize {
        width: u32,
        height: u32,
    },
    Clipboard(String),
    ClipboardImage(NativeClipboardImage),
    DriveActivity(RdpDriveActivityEntry),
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
    Mouse {
        x: i32,
        y: i32,
        mask: u32,
    },
    MonitorMouse {
        monitor_index: u32,
        x: i32,
        y: i32,
        mask: u32,
        delta_y: i16,
        delta_x: i16,
    },
    Key {
        pressed: bool,
        keysym: u32,
    },
    Clipboard(String),
    ClipboardImage(Arc<NativeClipboardImage>),
    Resize {
        width: u32,
        height: u32,
    },
    SelectMonitor(u32),
    SubscribeMonitors(Vec<u32>),
    SetMonitorLayout(RdpMonitorLayoutPreset),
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
        let _ = self.tx.send(RdpOutbound::Mouse { x, y, mask });
    }

    pub fn send_monitor_mouse(
        &self,
        monitor_index: u32,
        x: i32,
        y: i32,
        mask: u32,
        delta_y: i16,
        delta_x: i16,
    ) {
        let _ = self.tx.send(RdpOutbound::MonitorMouse {
            monitor_index,
            x,
            y,
            mask,
            delta_y,
            delta_x,
        });
    }

    pub fn send_key(&self, keysym: u32, pressed: bool) {
        let _ = self.tx.send(RdpOutbound::Key { pressed, keysym });
    }

    pub fn send_clipboard(&self, text: &str) {
        let _ = self.tx.send(RdpOutbound::Clipboard(text.to_string()));
    }

    pub fn send_clipboard_image(&self, image: Arc<NativeClipboardImage>) {
        let _ = self.tx.send(RdpOutbound::ClipboardImage(image));
    }

    pub fn send_resize(&self, width: u32, height: u32) {
        let _ = self.tx.send(RdpOutbound::Resize { width, height });
    }

    pub fn select_monitor(&self, monitor_index: u32) {
        let _ = self.tx.send(RdpOutbound::SelectMonitor(monitor_index));
    }

    pub fn subscribe_monitors(&self, monitors: Vec<u32>) {
        let _ = self.tx.send(RdpOutbound::SubscribeMonitors(monitors));
    }

    pub fn set_monitor_layout(&self, preset: RdpMonitorLayoutPreset) {
        let _ = self.tx.send(RdpOutbound::SetMonitorLayout(preset));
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

fn is_shift_modifier(keysym: u32) -> bool {
    matches!(keysym, 0xFFE1 | 0xFFE2)
}

fn opposite_ascii_letter_keysym(keysym: u32) -> Option<u32> {
    match keysym {
        0x0041..=0x005A | 0x0061..=0x007A => Some(keysym ^ 0x20),
        _ => None,
    }
}

/// Pure key-event mapper for Direct RDP sessions (returns up to 2 ordered `Operation`s):
/// - Always sends hardware scan codes (`Operation::KeyPressed`/`KeyReleased`) for modifiers,
///   special keys (arrows, Enter, Backspace, Escape, Function keys), `Space`, and shortcut chords
///   (`Ctrl`/`Alt`/`Win` held) so OS shortcuts and navigation work cleanly across all keyboards.
/// - Keeps `Operation::UnicodeKeyPressed`/`UnicodeKeyReleased` for all printable letters, digits,
///   punctuation, and non-ASCII characters when no shortcut modifier is held so non-QWERTY remote
///   Windows keyboard layouts (AZERTY, QWERTZ, Dvorak, Colemak, UK/ES/DE/JP) never suffer key
///   mismapping (unlike Versyx Native v2, RDP cannot query the remote server's active `HKL`).
/// - When transitioning a held printable key into a shortcut chord (e.g. pressing `Ctrl` while a
///   Unicode key is still active), emits `UnicodeKeyReleased` BEFORE the scancode press so the
///   remote server never holds a stuck Unicode key.
fn map_rdp_key_operations(
    pressed: bool,
    keysym: u32,
    held_shortcut_mods: &mut HashSet<u32>,
    held_shift_mods: &mut HashSet<u32>,
    active_unicode_keys: &mut HashMap<u32, char>,
) -> Vec<Operation> {
    let mut ops = Vec::with_capacity(2);
    if is_shortcut_modifier(keysym) {
        if pressed {
            held_shortcut_mods.insert(keysym);
        } else {
            held_shortcut_mods.remove(&keysym);
        }
        if let Some((ext, code)) = keysym_to_rdp_scancode(keysym) {
            let sc = Scancode::from_u8(ext, code);
            ops.push(if pressed {
                Operation::KeyPressed(sc)
            } else {
                Operation::KeyReleased(sc)
            });
        }
        return ops;
    }
    if is_shift_modifier(keysym) {
        if pressed {
            held_shift_mods.insert(keysym);
        } else {
            held_shift_mods.remove(&keysym);
        }
        if let Some((ext, code)) = keysym_to_rdp_scancode(keysym) {
            let sc = Scancode::from_u8(ext, code);
            ops.push(if pressed {
                Operation::KeyPressed(sc)
            } else {
                Operation::KeyReleased(sc)
            });
        }
        return ops;
    }

    if pressed {
        let prefer_scancode = !held_shortcut_mods.is_empty() || keysym == 0x0020;

        if prefer_scancode && let Some((ext, code)) = keysym_to_rdp_scancode(keysym) {
            // Release any prior active Unicode press for this key (or opposite case) BEFORE
            // switching to hardware scancode so the remote RDP server never leaks a held key.
            if let Some(prev_ch) = active_unicode_keys.remove(&keysym) {
                ops.push(Operation::UnicodeKeyReleased(prev_ch));
            }
            if let Some(alt) = opposite_ascii_letter_keysym(keysym)
                && let Some(prev_alt) = active_unicode_keys.remove(&alt)
            {
                ops.push(Operation::UnicodeKeyReleased(prev_alt));
            }
            ops.push(Operation::KeyPressed(Scancode::from_u8(ext, code)));
            return ops;
        }
        if let Some(ch) = keysym_to_unicode_char(keysym) {
            if let Some(prev_ch) = active_unicode_keys.insert(keysym, ch)
                && prev_ch != ch
            {
                ops.push(Operation::UnicodeKeyReleased(prev_ch));
            }
            ops.push(Operation::UnicodeKeyPressed(ch));
        } else if let Some((ext, code)) = keysym_to_rdp_scancode(keysym) {
            ops.push(Operation::KeyPressed(Scancode::from_u8(ext, code)));
        }
    } else if let Some(ch) = active_unicode_keys.remove(&keysym).or_else(|| {
        opposite_ascii_letter_keysym(keysym).and_then(|alt| active_unicode_keys.remove(&alt))
    }) {
        ops.push(Operation::UnicodeKeyReleased(ch));
    } else if let Some((ext, code)) = keysym_to_rdp_scancode(keysym) {
        ops.push(Operation::KeyReleased(Scancode::from_u8(ext, code)));
    } else if let Some(ch) = keysym_to_unicode_char(keysym) {
        ops.push(Operation::UnicodeKeyReleased(ch));
    }
    ops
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

    fn channel_options(&self) -> ChannelOptions {
        self.0.channel_options()
    }

    fn max_message_size(&self) -> Option<usize> {
        Some(MAX_RDP_AUDIO_CHANNEL_MSG_BYTES)
    }

    fn message_context(&self) -> Option<u64> {
        self.0.message_context()
    }

    fn start(&mut self) -> PduResult<Vec<SvcMessage>> {
        self.0.start()
    }

    fn process(&mut self, payload: &[u8]) -> PduResult<Vec<SvcMessage>> {
        self.0.process(payload)
    }

    fn process_with_context(&mut self, context: u64, payload: &[u8]) -> PduResult<Vec<SvcMessage>> {
        self.0.process_with_context(context, payload)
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

/// Bounded `SvcProcessor` wrapper enforcing `MAX_RDP_CLIPRDR_MSG_BYTES` on static `cliprdr`
/// wire reassembly so a hostile RDP server cannot allocate unbounded clipboard buffers.
#[derive(Debug)]
pub struct BoundedCliprdrSvc(CliprdrClient);

impl BoundedCliprdrSvc {
    pub fn new(inner: CliprdrClient) -> Self {
        Self(inner)
    }

    pub fn initiate_copy(
        &mut self,
        formats: &[ClipboardFormat],
    ) -> PduResult<SvcProcessorMessages<Self>> {
        let msgs = self.0.initiate_copy(formats)?;
        Ok(SvcProcessorMessages::new(Vec::<SvcMessage>::from(msgs)))
    }

    pub fn initiate_paste_if_nonempty(
        &mut self,
        format: ClipboardFormatId,
    ) -> PduResult<Option<SvcProcessorMessages<Self>>> {
        let msgs: Vec<SvcMessage> = self.0.initiate_paste(format)?.into();
        if msgs.is_empty() {
            Ok(None)
        } else {
            Ok(Some(SvcProcessorMessages::new(msgs)))
        }
    }

    pub fn submit_format_data(
        &mut self,
        response: OwnedFormatDataResponse,
    ) -> PduResult<SvcProcessorMessages<Self>> {
        let msgs = self.0.submit_format_data(response)?;
        Ok(SvcProcessorMessages::new(Vec::<SvcMessage>::from(msgs)))
    }
}

impl_as_any!(BoundedCliprdrSvc);

impl SvcProcessor for BoundedCliprdrSvc {
    fn channel_name(&self) -> ChannelName {
        self.0.channel_name()
    }

    fn compression_condition(&self) -> CompressionCondition {
        self.0.compression_condition()
    }

    fn channel_options(&self) -> ChannelOptions {
        self.0.channel_options()
    }

    fn max_message_size(&self) -> Option<usize> {
        Some(MAX_RDP_CLIPRDR_MSG_BYTES)
    }

    fn message_context(&self) -> Option<u64> {
        self.0.message_context()
    }

    fn start(&mut self) -> PduResult<Vec<SvcMessage>> {
        self.0.start()
    }

    fn process(&mut self, payload: &[u8]) -> PduResult<Vec<SvcMessage>> {
        self.0.process(payload)
    }

    fn process_with_context(&mut self, context: u64, payload: &[u8]) -> PduResult<Vec<SvcMessage>> {
        self.0.process_with_context(context, payload)
    }
}

impl SvcClientProcessor for BoundedCliprdrSvc {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RequestedClipKind {
    UnicodeText,
    AnsiText,
    Png,
    Dib,
}

#[derive(Clone, Default)]
enum LocalRdpClipboard {
    #[default]
    Empty,
    Text(String),
    Image(Arc<NativeClipboardImage>),
}

fn build_local_clip_formats(local: &LocalRdpClipboard) -> Vec<ClipboardFormat> {
    match local {
        LocalRdpClipboard::Empty => Vec::new(),
        LocalRdpClipboard::Text(s) if s.is_empty() => Vec::new(),
        LocalRdpClipboard::Text(_) => vec![
            ClipboardFormat::new(ClipboardFormatId::CF_UNICODETEXT),
            ClipboardFormat::new(ClipboardFormatId::CF_TEXT),
        ],
        LocalRdpClipboard::Image(_) => vec![
            ClipboardFormat::new(RDP_CLIP_FMT_PNG_ID)
                .with_name(ClipboardFormatName::new_static("PNG")),
            ClipboardFormat::new(ClipboardFormatId::CF_DIBV5),
            ClipboardFormat::new(ClipboardFormatId::CF_DIB),
        ],
    }
}

fn is_png_format_name(name: &ClipboardFormatName) -> bool {
    let val = name.value().trim();
    val.eq_ignore_ascii_case("PNG") || val.eq_ignore_ascii_case("image/png")
}

const MAX_RDP_PENDING_CLIP_REQUESTS: usize = 64;

#[derive(Debug)]
enum ClipCmd {
    Ready,
    AdvertiseLocal,
    RemoteCopyAvailable {
        format_id: ClipboardFormatId,
        kind: RequestedClipKind,
    },
    RemoteFormatDataResponse(Option<Vec<u8>>),
    RespondFormatData(ClipboardFormatId),
}

#[derive(Debug, PartialEq, Eq)]
enum RemoteClipAction {
    Text(String),
    Image { is_png: bool, bytes: Vec<u8> },
}

fn decode_remote_clip_response(kind: RequestedClipKind, raw: &[u8]) -> Option<RemoteClipAction> {
    if raw.is_empty() {
        return None;
    }
    match kind {
        RequestedClipKind::Png => {
            if raw.len() <= MAX_NATIVE_CLIPBOARD_IMAGE_BYTES {
                Some(RemoteClipAction::Image {
                    is_png: true,
                    bytes: raw.to_vec(),
                })
            } else {
                None
            }
        }
        RequestedClipKind::Dib => {
            if raw.len() <= MAX_CLIPBOARD_IMAGE_RGBA_BYTES + 4096 {
                Some(RemoteClipAction::Image {
                    is_png: false,
                    bytes: raw.to_vec(),
                })
            } else {
                None
            }
        }
        RequestedClipKind::AnsiText => {
            let capped_raw = if raw.len() > MAX_RDP_CLIPBOARD_RAW_BYTES {
                &raw[..MAX_RDP_CLIPBOARD_RAW_BYTES]
            } else {
                raw
            };
            let end = capped_raw
                .iter()
                .position(|&b| b == 0)
                .unwrap_or(capped_raw.len());
            let mut text = decode_windows_1252(&capped_raw[..end]).replace("\r\n", "\n");
            if text.len() > MAX_RDP_CLIPBOARD_UTF8_BYTES {
                let mut bound = MAX_RDP_CLIPBOARD_UTF8_BYTES;
                while bound > 0 && !text.is_char_boundary(bound) {
                    bound -= 1;
                }
                text.truncate(bound);
            }
            Some(RemoteClipAction::Text(text))
        }
        RequestedClipKind::UnicodeText => {
            let capped_raw = if raw.len() > MAX_RDP_CLIPBOARD_RAW_BYTES {
                &raw[..MAX_RDP_CLIPBOARD_RAW_BYTES]
            } else {
                raw
            };
            let u16s: Vec<u16> = capped_raw
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_le_bytes(*c))
                .take_while(|&u| u != 0)
                .collect();
            let mut text = String::from_utf16_lossy(&u16s).replace("\r\n", "\n");
            if text.len() > MAX_RDP_CLIPBOARD_UTF8_BYTES {
                let mut bound = MAX_RDP_CLIPBOARD_UTF8_BYTES;
                while bound > 0 && !text.is_char_boundary(bound) {
                    bound -= 1;
                }
                text.truncate(bound);
            }
            Some(RemoteClipAction::Text(text))
        }
    }
}

/// Strict MS-RDPECLIP FIFO state machine for both directions:
/// - Client -> Server pastes (`in_flight_remote_pastes`): only pushes AFTER `initiate_paste`
///   succeeds when `cliprdr_ready == true` (deferring pre-`Ready` `FormatList`s cleanly).
/// - Server -> Client `FormatDataRequest`s (`pending_format_data_requests`): guarantees responses
///   always go out in exact wire arrival order even when async `CF_DIB`/`CF_DIBV5` encoding is
///   interleaved with synchronous `PNG`/text responses (`[MS-RDPECLIP] 3.1.5.4.2`).
#[derive(Debug, Default)]
struct RdpClipFifoState {
    ready: bool,
    pending_local_clipboard: bool,
    pending_remote_paste: Option<(ClipboardFormatId, RequestedClipKind)>,
    in_flight_remote_pastes: VecDeque<RequestedClipKind>,
    pending_format_data_requests: VecDeque<ClipboardFormatId>,
    format_data_encode_in_flight: bool,
}

enum FormatDataRequestStep {
    Immediate(OwnedFormatDataResponse),
    SpawnDibEncode {
        image: Arc<NativeClipboardImage>,
        v5: bool,
    },
}

impl RdpClipFifoState {
    fn on_remote_copy(
        &mut self,
        format_id: ClipboardFormatId,
        kind: RequestedClipKind,
    ) -> Option<(ClipboardFormatId, RequestedClipKind)> {
        if !self.ready {
            self.pending_remote_paste = Some((format_id, kind));
            None
        } else if self.in_flight_remote_pastes.len() >= MAX_RDP_PENDING_CLIP_REQUESTS {
            None
        } else {
            Some((format_id, kind))
        }
    }

    fn on_ready(&mut self) -> (bool, Option<(ClipboardFormatId, RequestedClipKind)>) {
        self.ready = true;
        let advertise = std::mem::take(&mut self.pending_local_clipboard);
        let paste = if self.in_flight_remote_pastes.len() < MAX_RDP_PENDING_CLIP_REQUESTS {
            self.pending_remote_paste.take()
        } else {
            None
        };
        (advertise, paste)
    }

    fn record_paste_sent(&mut self, kind: RequestedClipKind) {
        self.in_flight_remote_pastes.push_back(kind);
    }

    fn on_remote_format_data_response(&mut self, raw: Option<&[u8]>) -> Option<RemoteClipAction> {
        let kind = self.in_flight_remote_pastes.pop_front()?;
        let bytes = raw?;
        decode_remote_clip_response(kind, bytes)
    }

    fn enqueue_format_data_request(&mut self, fmt_id: ClipboardFormatId) {
        if self.pending_format_data_requests.len() < MAX_RDP_PENDING_CLIP_REQUESTS {
            self.pending_format_data_requests.push_back(fmt_id);
        }
    }

    fn pop_next_format_data_step(
        &mut self,
        local: &LocalRdpClipboard,
    ) -> Option<FormatDataRequestStep> {
        if self.format_data_encode_in_flight {
            return None;
        }
        let fmt_id = self.pending_format_data_requests.pop_front()?;
        let step = match local {
            LocalRdpClipboard::Text(text) => {
                let crlf = text.replace("\r\n", "\n").replace('\n', "\r\n");
                if fmt_id == ClipboardFormatId::CF_UNICODETEXT {
                    let mut bytes = Vec::with_capacity((crlf.len() + 1) * 2);
                    for u in crlf.encode_utf16() {
                        bytes.extend_from_slice(&u.to_le_bytes());
                    }
                    bytes.extend_from_slice(&0u16.to_le_bytes());
                    FormatDataRequestStep::Immediate(OwnedFormatDataResponse::new_data(bytes))
                } else if fmt_id == ClipboardFormatId::CF_TEXT {
                    let mut bytes = encode_windows_1252(&crlf);
                    bytes.push(0);
                    FormatDataRequestStep::Immediate(OwnedFormatDataResponse::new_data(bytes))
                } else {
                    FormatDataRequestStep::Immediate(OwnedFormatDataResponse::new_error())
                }
            }
            LocalRdpClipboard::Image(img) => {
                if fmt_id == RDP_CLIP_FMT_PNG_ID {
                    FormatDataRequestStep::Immediate(OwnedFormatDataResponse::new_data(
                        img.png_bytes.clone(),
                    ))
                } else if fmt_id == ClipboardFormatId::CF_DIBV5
                    || fmt_id == ClipboardFormatId::CF_DIB
                {
                    self.format_data_encode_in_flight = true;
                    FormatDataRequestStep::SpawnDibEncode {
                        image: Arc::clone(img),
                        v5: fmt_id == ClipboardFormatId::CF_DIBV5,
                    }
                } else {
                    FormatDataRequestStep::Immediate(OwnedFormatDataResponse::new_error())
                }
            }
            LocalRdpClipboard::Empty => {
                FormatDataRequestStep::Immediate(OwnedFormatDataResponse::new_error())
            }
        };
        Some(step)
    }

    fn finish_dib_encode(&mut self) {
        self.format_data_encode_in_flight = false;
    }
}

#[derive(Debug)]
struct AgentCliprdrBackend {
    cmd_tx: mpsc::UnboundedSender<ClipCmd>,
    suppress_sync_paste_err: Arc<AtomicBool>,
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
            Some((
                ClipboardFormatId::CF_UNICODETEXT,
                RequestedClipKind::UnicodeText,
            ))
        } else if available_formats
            .iter()
            .any(|f| f.id == ClipboardFormatId::CF_TEXT)
        {
            Some((ClipboardFormatId::CF_TEXT, RequestedClipKind::AnsiText))
        } else if let Some(png_fmt) = available_formats
            .iter()
            .find(|f| f.name.as_ref().is_some_and(is_png_format_name))
        {
            Some((png_fmt.id, RequestedClipKind::Png))
        } else if available_formats
            .iter()
            .any(|f| f.id == ClipboardFormatId::CF_DIBV5)
        {
            Some((ClipboardFormatId::CF_DIBV5, RequestedClipKind::Dib))
        } else if available_formats
            .iter()
            .any(|f| f.id == ClipboardFormatId::CF_DIB)
        {
            Some((ClipboardFormatId::CF_DIB, RequestedClipKind::Dib))
        } else {
            None
        };
        if let Some((format_id, kind)) = preferred {
            let _ = self
                .cmd_tx
                .send(ClipCmd::RemoteCopyAvailable { format_id, kind });
        }
    }

    fn on_format_data_request(&mut self, request: FormatDataRequest) {
        let _ = self.cmd_tx.send(ClipCmd::RespondFormatData(request.format));
    }

    fn on_format_data_response(&mut self, response: FormatDataResponse<'_>) {
        if response.is_error() {
            if self.suppress_sync_paste_err.load(Ordering::Acquire) {
                return;
            }
            let _ = self.cmd_tx.send(ClipCmd::RemoteFormatDataResponse(None));
            return;
        }
        let raw = response.data();
        let capped = if raw.len() > MAX_RDP_CLIPRDR_MSG_BYTES {
            None
        } else {
            Some(raw.to_vec())
        };
        let _ = self.cmd_tx.send(ClipCmd::RemoteFormatDataResponse(capped));
    }

    fn on_file_contents_request(&mut self, _request: FileContentsRequest) {}
    fn on_file_contents_response(&mut self, _response: FileContentsResponse<'_>) {}
    fn on_lock(&mut self, _data_id: LockDataId) {}
    fn on_unlock(&mut self, _data_id: LockDataId) {}
}

/// Normalized, MS-RDPBCGR / MS-RDPEDISP-compliant multi-monitor layout plan for Direct RDP.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RdpMonitorLayoutPlan {
    pub monitors: Vec<MonitorInfo>,
    pub virtual_width: u32,
    pub virtual_height: u32,
    pub virtual_origin_x: i32,
    pub virtual_origin_y: i32,
}

impl RdpMonitorLayoutPlan {
    pub fn single(width: u32, height: u32) -> Self {
        let w = (width.clamp(200, 4096) & !1).max(200);
        let h = height.clamp(200, 4096);
        Self {
            monitors: vec![MonitorInfo {
                index: 0,
                name: "Display 1".into(),
                width: w,
                height: h,
                x: 0,
                y: 0,
                primary: true,
                hdr: false,
            }],
            virtual_width: w,
            virtual_height: h,
            virtual_origin_x: 0,
            virtual_origin_y: 0,
        }
    }

    pub fn from_single_actual(width: u32, height: u32) -> Self {
        let w = width.clamp(1, u32::from(MAX_RDP_WIDTH));
        let h = height.clamp(1, u32::from(MAX_RDP_HEIGHT));
        Self {
            monitors: vec![MonitorInfo {
                index: 0,
                name: "Display 1".into(),
                width: w,
                height: h,
                x: 0,
                y: 0,
                primary: true,
                hdr: false,
            }],
            virtual_width: w,
            virtual_height: h,
            virtual_origin_x: 0,
            virtual_origin_y: 0,
        }
    }

    pub fn is_multi_monitor(&self) -> bool {
        self.monitors.len() > 1
    }

    /// Returns `(fb_x, fb_y, width, height)` inside the virtual `DecodedImage` framebuffer.
    pub fn monitor_fb_rect(&self, monitor_index: u32) -> Option<(u32, u32, u32, u32)> {
        let m = self.monitors.iter().find(|m| m.index == monitor_index)?;
        let fb_x = u32::try_from(i64::from(m.x) - i64::from(self.virtual_origin_x)).ok()?;
        let fb_y = u32::try_from(i64::from(m.y) - i64::from(self.virtual_origin_y)).ok()?;
        if fb_x.saturating_add(m.width) > self.virtual_width
            || fb_y.saturating_add(m.height) > self.virtual_height
        {
            return None;
        }
        Some((fb_x, fb_y, m.width, m.height))
    }

    /// Converts the plan into MS-RDPBCGR `ClientMonitorData` + `ClientMonitorExtendedData`.
    /// Note: `[MS-RDPBCGR] 2.2.1.3.6.1` specifies inclusive `right = left + width - 1` and
    /// `bottom = top + height - 1`.
    pub fn to_gcc_monitor_data(&self) -> (ClientMonitorData, ClientMonitorExtendedData) {
        let mut monitors = Vec::with_capacity(self.monitors.len());
        let mut ext = Vec::with_capacity(self.monitors.len());
        for m in &self.monitors {
            let right = m.x.saturating_add(m.width as i32).saturating_sub(1);
            let bottom = m.y.saturating_add(m.height as i32).saturating_sub(1);
            let flags = if m.primary {
                GccMonitorFlags::PRIMARY
            } else {
                GccMonitorFlags::empty()
            };
            monitors.push(GccMonitor {
                left: m.x,
                top: m.y,
                right,
                bottom,
                flags,
            });
            let orientation = if m.height > m.width {
                GccMonitorOrientation::Portrait
            } else {
                GccMonitorOrientation::Landscape
            };
            ext.push(ExtendedMonitorInfo {
                physical_width: (m.width.saturating_mul(254) / 960).clamp(100, 2000),
                physical_height: (m.height.saturating_mul(254) / 960).clamp(100, 2000),
                orientation,
                desktop_scale_factor: 100,
                device_scale_factor: 100,
            });
        }
        (
            ClientMonitorData { monitors },
            ClientMonitorExtendedData {
                extended_monitors_info: ext,
            },
        )
    }

    /// Converts the plan into a validated MS-RDPEDISP `DisplayControlMonitorLayout` for runtime
    /// `SetMonitorLayout` changes without reconnecting.
    pub fn to_display_control_layout(&self) -> Result<DisplayControlMonitorLayout, String> {
        let mut entries = Vec::with_capacity(self.monitors.len());
        for m in &self.monitors {
            let entry = if m.primary {
                MonitorLayoutEntry::new_primary(m.width, m.height)
            } else {
                MonitorLayoutEntry::new_secondary(m.width, m.height)
            }
            .map_err(|e| format!("Invalid RDP monitor dimensions: {e}"))?
            .with_position(m.x, m.y)
            .map_err(|e| format!("Invalid RDP monitor position: {e}"))?
            .with_orientation(if m.height > m.width {
                DispMonitorOrientation::Portrait
            } else {
                DispMonitorOrientation::Landscape
            });
            entries.push(entry);
        }
        DisplayControlMonitorLayout::new(&entries)
            .map_err(|e| format!("Invalid RDP multi-monitor layout: {e}"))
    }

    /// Adopts an authoritative server-reported `[MS-RDPBCGR] 2.2.12.1` `MonitorLayoutPdu` monitor
    /// list when it fits cleanly inside the active `(desktop_w, desktop_h)` framebuffer.
    pub fn from_gcc_monitors(
        gcc_monitors: &[GccMonitor],
        desktop_w: u32,
        desktop_h: u32,
    ) -> Option<Self> {
        if gcc_monitors.is_empty() || gcc_monitors.len() > MAX_RDP_MONITORS {
            return None;
        }
        let mut parsed = Vec::with_capacity(gcc_monitors.len());
        for (i, gm) in gcc_monitors.iter().enumerate() {
            let w_i64 = i64::from(gm.right) - i64::from(gm.left) + 1;
            let h_i64 = i64::from(gm.bottom) - i64::from(gm.top) + 1;
            let w = u32::try_from(w_i64).ok()?;
            let h = u32::try_from(h_i64).ok()?;
            if w < 200 || h < 200 {
                return None;
            }
            parsed.push(MonitorInfo {
                index: i as u32,
                name: format!("Display {}", i + 1),
                width: w,
                height: h,
                x: gm.left,
                y: gm.top,
                primary: gm.flags.contains(GccMonitorFlags::PRIMARY),
                hdr: false,
            });
        }
        if !parsed.iter().any(|m| m.primary) {
            parsed[0].primary = true;
        }
        let (ox, oy, vw, vh) = compute_plan_bounds(&parsed)?;
        if vw != desktop_w || vh != desktop_h {
            return None;
        }
        Some(Self {
            monitors: parsed,
            virtual_width: vw,
            virtual_height: vh,
            virtual_origin_x: ox,
            virtual_origin_y: oy,
        })
    }

    /// Converts a capability-fitted `DisplayControlMonitorLayout` back into an exact
    /// `RdpMonitorLayoutPlan` so `pending_layout` matches the dimensions the server will honor.
    pub fn from_display_control_layout(layout: &DisplayControlMonitorLayout) -> Option<Self> {
        let entries = layout.monitors();
        if entries.is_empty() || entries.len() > MAX_RDP_MONITORS {
            return None;
        }
        let mut parsed = Vec::with_capacity(entries.len());
        for (i, entry) in entries.iter().enumerate() {
            let (x, y) = entry.position()?;
            let (w, h) = entry.dimensions();
            if w < 200 || h < 200 {
                return None;
            }
            parsed.push(MonitorInfo {
                index: i as u32,
                name: format!("Display {}", i + 1),
                width: w,
                height: h,
                x,
                y,
                primary: entry.is_primary(),
                hdr: false,
            });
        }
        if !parsed.iter().any(|m| m.primary) {
            parsed[0].primary = true;
        }
        let (ox, oy, vw, vh) = compute_plan_bounds(&parsed)?;
        Some(Self {
            monitors: parsed,
            virtual_width: vw,
            virtual_height: vh,
            virtual_origin_x: ox,
            virtual_origin_y: oy,
        })
    }
}

fn compute_plan_bounds(monitors: &[MonitorInfo]) -> Option<(i32, i32, u32, u32)> {
    if monitors.is_empty() {
        return None;
    }
    let mut min_x = i64::MAX;
    let mut min_y = i64::MAX;
    let mut max_x = i64::MIN;
    let mut max_y = i64::MIN;
    for m in monitors {
        let x0 = i64::from(m.x);
        let y0 = i64::from(m.y);
        let x1 = x0.saturating_add(i64::from(m.width));
        let y1 = y0.saturating_add(i64::from(m.height));
        min_x = min_x.min(x0);
        min_y = min_y.min(y0);
        max_x = max_x.max(x1);
        max_y = max_y.max(y1);
    }
    let vw = u32::try_from(max_x - min_x).ok()?;
    let vh = u32::try_from(max_y - min_y).ok()?;
    let ox = i32::try_from(min_x).ok()?;
    let oy = i32::try_from(min_y).ok()?;
    if vw == 0 || vh == 0 || vw > u32::from(MAX_RDP_WIDTH) || vh > u32::from(MAX_RDP_HEIGHT) {
        return None;
    }
    Some((ox, oy, vw, vh))
}

/// Enumerates active local Windows displays (primary first) for `RdpMonitorLayoutPreset::MatchLocal`.
pub fn enumerate_local_monitors() -> Vec<MonitorInfo> {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::Foundation::{LPARAM, RECT};
        use windows::Win32::Graphics::Gdi::{
            EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO,
        };
        use windows::core::BOOL;

        const MONITORINFOF_PRIMARY: u32 = 1;

        unsafe extern "system" fn enum_proc(
            hmon: HMONITOR,
            _hdc: HDC,
            _rect: *mut RECT,
            data: LPARAM,
        ) -> BOOL {
            let out = unsafe { &mut *(data.0 as *mut Vec<(i32, i32, u32, u32, bool)>) };
            let mut info = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if unsafe { GetMonitorInfoW(hmon, &mut info).as_bool() } {
                let w = info.rcMonitor.right.saturating_sub(info.rcMonitor.left);
                let h = info.rcMonitor.bottom.saturating_sub(info.rcMonitor.top);
                if w >= 200 && h >= 200 {
                    let is_primary = (info.dwFlags & MONITORINFOF_PRIMARY) != 0;
                    out.push((info.rcMonitor.left, info.rcMonitor.top, w as u32, h as u32, is_primary));
                }
            }
            BOOL(1)
        }

        let mut raw: Vec<(i32, i32, u32, u32, bool)> = Vec::new();
        let ptr = &mut raw as *mut Vec<(i32, i32, u32, u32, bool)> as isize;
        let _ = unsafe { EnumDisplayMonitors(None, None, Some(enum_proc), LPARAM(ptr)) };
        // Place primary monitor first, then left-to-right / top-to-bottom.
        raw.sort_by_key(|(x, y, _, _, primary)| (!*primary, *x, *y));
        raw.into_iter()
            .take(MAX_RDP_MONITORS)
            .enumerate()
            .map(|(i, (x, y, width, height, primary))| MonitorInfo {
                index: i as u32,
                name: format!("Display {}", i + 1),
                width,
                height,
                x,
                y,
                primary: primary || i == 0,
                hdr: false,
            })
            .collect()
    }
    #[cfg(not(target_os = "windows"))]
    {
        Vec::new()
    }
}

/// Builds a strictly validated, MS-RDPBCGR & MS-RDPEDISP-compatible multi-monitor layout plan
/// (1..=4 monitors, primary at `(0, 0)`, even widths `>= 200`, bounding box `<= 7680 × 4320`).
pub fn build_rdp_monitor_layout(
    preset: RdpMonitorLayoutPreset,
    base_w: u32,
    base_h: u32,
    local_monitors: Option<&[MonitorInfo]>,
) -> RdpMonitorLayoutPlan {
    match preset {
        RdpMonitorLayoutPreset::Single => RdpMonitorLayoutPlan::single(base_w, base_h),
        RdpMonitorLayoutPreset::Dual1080p => RdpMonitorLayoutPlan {
            monitors: vec![
                MonitorInfo {
                    index: 0,
                    name: "Display 1".into(),
                    width: 1920,
                    height: 1080,
                    x: 0,
                    y: 0,
                    primary: true,
                    hdr: false,
                },
                MonitorInfo {
                    index: 1,
                    name: "Display 2".into(),
                    width: 1920,
                    height: 1080,
                    x: 1920,
                    y: 0,
                    primary: false,
                    hdr: false,
                },
            ],
            virtual_width: 3840,
            virtual_height: 1080,
            virtual_origin_x: 0,
            virtual_origin_y: 0,
        },
        RdpMonitorLayoutPreset::Dual1440p => RdpMonitorLayoutPlan {
            monitors: vec![
                MonitorInfo {
                    index: 0,
                    name: "Display 1".into(),
                    width: 2560,
                    height: 1440,
                    x: 0,
                    y: 0,
                    primary: true,
                    hdr: false,
                },
                MonitorInfo {
                    index: 1,
                    name: "Display 2".into(),
                    width: 2560,
                    height: 1440,
                    x: 2560,
                    y: 0,
                    primary: false,
                    hdr: false,
                },
            ],
            virtual_width: 5120,
            virtual_height: 1440,
            virtual_origin_x: 0,
            virtual_origin_y: 0,
        },
        RdpMonitorLayoutPreset::MatchLocal => {
            let owned_local;
            let src = match local_monitors {
                Some(slice) => slice,
                None => {
                    owned_local = enumerate_local_monitors();
                    &owned_local
                }
            };
            if src.is_empty() {
                return RdpMonitorLayoutPlan::single(base_w, base_h);
            }
            if src.len() == 1 {
                return RdpMonitorLayoutPlan::single(src[0].width, src[0].height);
            }

            // Pick primary (first with primary==true, else 0) and put it at index 0.
            let prim_pos = src.iter().position(|m| m.primary).unwrap_or(0);
            let mut ordered: Vec<MonitorInfo> = Vec::with_capacity(src.len().min(MAX_RDP_MONITORS));
            ordered.push(src[prim_pos].clone());
            for (idx, m) in src.iter().enumerate() {
                if idx != prim_pos && ordered.len() < MAX_RDP_MONITORS {
                    ordered.push(m.clone());
                }
            }
            let origin_x = ordered[0].x;
            let origin_y = ordered[0].y;
            let mut candidate: Vec<MonitorInfo> = ordered
                .iter()
                .enumerate()
                .map(|(i, m)| MonitorInfo {
                    index: i as u32,
                    name: format!("Display {}", i + 1),
                    width: (m.width.clamp(200, 4096) & !1).max(200),
                    height: m.height.clamp(200, 4096),
                    x: m.x.saturating_sub(origin_x),
                    y: m.y.saturating_sub(origin_y),
                    primary: i == 0,
                    hdr: false,
                })
                .collect();

            // Check if exact relative local topology fits within 7680x4320 & passes MS-RDPEDISP
            // non-overlap/adjacency rules.
            if let Some((ox, oy, vw, vh)) = compute_plan_bounds(&candidate) {
                let plan = RdpMonitorLayoutPlan {
                    monitors: candidate.clone(),
                    virtual_width: vw,
                    virtual_height: vh,
                    virtual_origin_x: ox,
                    virtual_origin_y: oy,
                };
                if plan.to_display_control_layout().is_ok() {
                    return plan;
                }
            }

            // Fallback: pack monitors cleanly left-to-right starting at (0, 0), scaling down
            // proportionally if the combined width exceeds 7680 so every monitor fits strictly.
            let raw_total_w: u64 = candidate.iter().map(|m| u64::from(m.width)).sum();
            let max_w = u64::from(MAX_RDP_WIDTH);
            let mut cursor_x = 0i32;
            for m in &mut candidate {
                if raw_total_w > max_w {
                    let scaled_w = ((u64::from(m.width) * max_w) / raw_total_w) as u32;
                    let scaled_h = ((u64::from(m.height) * max_w) / raw_total_w) as u32;
                    m.width = (scaled_w.clamp(200, 4096) & !1).max(200);
                    m.height = scaled_h.clamp(200, u32::from(MAX_RDP_HEIGHT));
                }
                m.x = cursor_x;
                m.y = 0;
                cursor_x = cursor_x.saturating_add(m.width as i32);
            }
            // Final width guard in case rounding pushed sum past 7680
            while candidate.len() > 1
                && candidate.iter().map(|m| u64::from(m.width)).sum::<u64>() > max_w
            {
                candidate.pop();
            }
            let vw: u32 = candidate.iter().map(|m| m.width).sum();
            let vh: u32 = candidate
                .iter()
                .map(|m| m.height)
                .max()
                .unwrap_or(base_h.clamp(200, 4096))
                .min(u32::from(MAX_RDP_HEIGHT));
            RdpMonitorLayoutPlan {
                monitors: candidate,
                virtual_width: vw,
                virtual_height: vh,
                virtual_origin_x: 0,
                virtual_origin_y: 0,
            }
        }
    }
}

/// Crops a monitor sub-rectangle `(rx, ry, rw, rh)` from a tightly-packed virtual desktop RGBA
/// buffer (`src_w × src_h`). Returns `None` if bounds overflow or `src` is truncated.
pub fn crop_rgba_subrect(
    src: &[u8],
    src_w: u32,
    src_h: u32,
    rx: u32,
    ry: u32,
    rw: u32,
    rh: u32,
) -> Option<Vec<u8>> {
    if rw == 0 || rh == 0 || rx.checked_add(rw)? > src_w || ry.checked_add(rh)? > src_h {
        return None;
    }
    let src_stride = (src_w as usize).checked_mul(4)?;
    let required_src = src_stride.checked_mul(src_h as usize)?;
    if src.len() < required_src {
        return None;
    }
    let dst_stride = (rw as usize).checked_mul(4)?;
    let dst_len = dst_stride.checked_mul(rh as usize)?;
    let mut out = vec![0u8; dst_len];
    let x_byte_off = (rx as usize).checked_mul(4)?;
    for row in 0..(rh as usize) {
        let src_start = (ry as usize + row) * src_stride + x_byte_off;
        let dst_start = row * dst_stride;
        out[dst_start..dst_start + dst_stride]
            .copy_from_slice(&src[src_start..src_start + dst_stride]);
    }
    Some(out)
}

/// Translates monitor-local mouse coordinates `(x, y)` into virtual-desktop FastPath coordinates.
pub fn translate_rdp_monitor_mouse(
    plan: &RdpMonitorLayoutPlan,
    monitor_index: u32,
    x: i32,
    y: i32,
) -> (u16, u16) {
    if let Some((fb_x, fb_y, mw, mh)) = plan.monitor_fb_rect(monitor_index) {
        let lx = x.clamp(0, mw.saturating_sub(1) as i32) as u32;
        let ly = y.clamp(0, mh.saturating_sub(1) as i32) as u32;
        let vx = fb_x.saturating_add(lx).min(u32::from(u16::MAX)) as u16;
        let vy = fb_y.saturating_add(ly).min(u32::from(u16::MAX)) as u16;
        (vx, vy)
    } else {
        (
            x.clamp(0, i32::from(u16::MAX)) as u16,
            y.clamp(0, i32::from(u16::MAX)) as u16,
        )
    }
}

fn build_rdp_config(
    host: &HostConfig,
    layout_plan: &RdpMonitorLayoutPlan,
) -> Result<Config, String> {
    let width = layout_plan.virtual_width.clamp(200, u32::from(MAX_RDP_WIDTH)) as u16;
    let height = layout_plan.virtual_height.clamp(200, u32::from(MAX_RDP_HEIGHT)) as u16;
    let (monitor_layout, monitor_extended_layout) = if layout_plan.is_multi_monitor() {
        let (gcc_mon, gcc_ext) = layout_plan.to_gcc_monitor_data();
        (Some(gcc_mon), Some(gcc_ext))
    } else {
        (None, None)
    };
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
        monitor_layout,
        desktop_scale_factor: 0,
        desktop_physical_size: None,
        desktop_orientation: None,
        device_scale_factor: None,
        monitor_extended_layout,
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
    let base_w = host.width.unwrap_or(1920).clamp(320, 4096);
    let base_h = host.height.unwrap_or(1080).clamp(240, 4096);
    let initial_preset = host.rdp_monitor_layout.unwrap_or_default();
    let requested_layout = tokio::task::spawn_blocking(move || {
        build_rdp_monitor_layout(initial_preset, base_w, base_h, None)
    })
    .await
    .map_err(|e| format!("Failed building RDP display layout: {e}"))?;

    let config = build_rdp_config(&host, &requested_layout)?;
    let ssh_enabled = host.ssh_tunnel.as_ref().is_some_and(|s| s.enabled);
    let active_transport = if ssh_enabled {
        ActiveTransportKind::SshTcp
    } else {
        ActiveTransportKind::Tcp
    };
    let addr = format!("{}:{}", host.hostname, host.port);
    tracing::info!("Direct RDP connecting to {addr}...");

    // Opt-in sandboxed RDPDR drive redirection (`\\tsclient\VersyxDesk`): prepare folder off-Tokio.
    let rdp_drive_requested = host.rdp_drive_redirection.unwrap_or(false);
    let rdp_drive_read_only = host.rdp_drive_read_only.unwrap_or(false);
    let (rdpdr_wake_tx, mut rdpdr_wake_rx) = mpsc::channel::<()>(2);
    let (rdpdr_act_tx, mut rdpdr_act_rx) = mpsc::channel::<RdpDriveActivityEntry>(64);
    let (prepared_rdpdr_root, rdp_shared_dir_display) = if rdp_drive_requested {
        let configured = host.rdp_shared_dir.clone();
        let canonical_root = tokio::task::spawn_blocking(move || {
            resolve_and_prepare_rdp_shared_dir(configured.as_deref())
        })
        .await
        .map_err(|e| format!("Failed initializing RDP Shared Drive: {e}"))??;
        let display = display_rdp_shared_dir(&canonical_root);
        (Some(canonical_root), Some(display))
    } else {
        (None, None)
    };
    let rdp_drive_enabled = prepared_rdpdr_root.is_some();

    let (clip_cmd_tx, mut clip_cmd_rx) = mpsc::unbounded_channel::<ClipCmd>();
    let (clip_decoded_img_tx, mut clip_decoded_img_rx) =
        mpsc::channel::<NativeClipboardImage>(2);
    let (clip_encoded_rsp_tx, mut clip_encoded_rsp_rx) =
        mpsc::channel::<OwnedFormatDataResponse>(2);
    let clip_decode_sem = Arc::new(Semaphore::new(1));
    let suppress_sync_paste_err = Arc::new(AtomicBool::new(false));

    let (audio_status_tx, mut audio_status_rx) =
        watch::channel::<Option<RdpAudioStatusSnapshot>>(None);
    let audio_tracker = Arc::new(Mutex::new(RdpAudioChannelTracker::new(
        audio_channel_enabled,
        audio_streaming.clone(),
    )));
    let local_clipboard = Arc::new(Mutex::new(LocalRdpClipboard::Empty));
    let clip_backend = AgentCliprdrBackend {
        cmd_tx: clip_cmd_tx,
        suppress_sync_paste_err: suppress_sync_paste_err.clone(),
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
        let transport_timeout = if ssh_enabled {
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
            .with_static_channel(BoundedCliprdrSvc::new(CliprdrClient::new(Box::new(
                clip_backend,
            ))));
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
        } else if rdp_drive_enabled {
            // MS-RDPEFS Appendix A<1>: Windows RDP servers silently ignore `rdpdr` unless `rdpsnd`
            // is also advertised! Register a permanently muted `rdpsnd` channel alongside `rdpdr`.
            let muted_flag = Arc::new(AtomicBool::new(false));
            let muted_tracker = Arc::new(Mutex::new(RdpAudioChannelTracker::new(
                false,
                muted_flag.clone(),
            )));
            let (muted_status_tx, _muted_status_rx) =
                watch::channel::<Option<RdpAudioStatusSnapshot>>(None);
            let muted_handler = VersyxRdpsndHandler::new(
                RdpAudioChannelKind::Svc,
                AudioSinkSlot::new(),
                muted_flag,
                Arc::new(AtomicU32::new(1)),
                muted_tracker,
                muted_status_tx,
            );
            connector = connector.with_static_channel(BoundedRdpsndSvc::new(
                Rdpsnd::new(Box::new(muted_handler))
                    .with_quality_mode(QualityMode::High)
                    .with_clock(Box::new(move || rdpsnd_clock_origin.elapsed())),
            ));
        }
        if let Some(canonical_root) = prepared_rdpdr_root {
            let rdpdr_backend = VersyxRdpdrBackend::spawn(
                canonical_root,
                rdp_drive_read_only,
                rdpdr_wake_tx.clone(),
                rdpdr_act_tx.clone(),
            )?;
            let rdpdr = Rdpdr::new(Box::new(rdpdr_backend), "VersyxDesk".to_string())
                .with_drives(Some(vec![(
                    RDP_DRIVE_DEVICE_ID,
                    RDP_DRIVE_SHARE_NAME.to_string(),
                )]));
            connector = connector.with_static_channel(BoundedRdpdrSvc::new(rdpdr));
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

        crate::ensure_rustls_crypto_provider();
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

    // Prefer authoritative server-reported MonitorLayoutPdu if provided; otherwise adopt the
    // requested multi-monitor layout only when the server honored its exact virtual desktop size.
    let mut active_layout = conn_res
        .monitor_layout
        .as_ref()
        .and_then(|ml| {
            RdpMonitorLayoutPlan::from_gcc_monitors(&ml.monitors, u32::from(width), u32::from(height))
        })
        .unwrap_or_else(|| {
            if requested_layout.is_multi_monitor()
                && requested_layout.virtual_width == u32::from(width)
                && requested_layout.virtual_height == u32::from(height)
            {
                requested_layout
            } else {
                RdpMonitorLayoutPlan::from_single_actual(u32::from(width), u32::from(height))
            }
        });
    let mut pending_layout: Option<RdpMonitorLayoutPlan> = None;
    let mut active_monitor: u32 = active_layout
        .monitors
        .iter()
        .find(|m| m.primary)
        .map(|m| m.index)
        .unwrap_or(0);
    let mut subscribed_monitors: Vec<u32> = Vec::new();
    let mut secondary_seqs: HashMap<u32, u64> = HashMap::new();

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
    let mut held_shift_mods: HashSet<u32> = HashSet::new();
    let mut active_unicode_keys: HashMap<u32, char> = HashMap::new();
    let mut clip_fifo = RdpClipFifoState::default();
    let mut frame_seq: u64 = 0;
    let mut frame_dirty = false;
    let mut last_frame_sent = tokio::time::Instant::now() - RDP_FRAME_MIN_INTERVAL;
    let flush_timer = tokio::time::sleep(Duration::from_secs(3600));
    tokio::pin!(flush_timer);
    let mut flush_timer_armed = false;

    let (ready_w, ready_h) = active_layout
        .monitor_fb_rect(active_monitor)
        .map(|(_, _, mw, mh)| (mw, mh))
        .unwrap_or((u32::from(width), u32::from(height)));

    if ev_tx
        .send(DirectRdpEvent::Ready {
            width: ready_w,
            height: ready_h,
            name: host.name.clone(),
            monitors: active_layout.monitors.clone(),
            active_monitor,
            multi_monitor_supported: true,
            audio_supported: true,
            audio_allowed: audio_channel_enabled,
            clipboard_image_supported: true,
            rdp_drive_enabled,
            rdp_drive_read_only,
            rdp_shared_dir: rdp_shared_dir_display,
            active_transport,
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
                        let full_w = u32::from(image.width());
                        let full_h = u32::from(image.height());
                        let primary_frame = if active_layout.is_multi_monitor()
                            && let Some((rx, ry, rw, rh)) =
                                active_layout.monitor_fb_rect(active_monitor)
                            && let Some(cropped) =
                                crop_rgba_subrect(image.data(), full_w, full_h, rx, ry, rw, rh)
                        {
                            Arc::new(RgbaFrame {
                                width: rw,
                                height: rh,
                                data: Arc::new(cropped),
                                seq: frame_seq,
                            })
                        } else {
                            Arc::new(RgbaFrame {
                                width: full_w,
                                height: full_h,
                                data: Arc::new(image.data().to_vec()),
                                seq: frame_seq,
                            })
                        };
                        permit.send(DirectRdpEvent::Frame(primary_frame));

                        // Also emit cropped MonitorFrame updates for subscribed secondary monitors
                        // (Side-by-Side & Pop-Out Monitor Windows) without stalling the primary loop.
                        if active_layout.is_multi_monitor() && !subscribed_monitors.is_empty() {
                            for &mon_idx in &subscribed_monitors {
                                if mon_idx == active_monitor {
                                    continue;
                                }
                                if let Ok(sub_permit) = ev_tx.try_reserve()
                                    && let Some((rx, ry, rw, rh)) =
                                        active_layout.monitor_fb_rect(mon_idx)
                                    && let Some(cropped) = crop_rgba_subrect(
                                        image.data(),
                                        full_w,
                                        full_h,
                                        rx,
                                        ry,
                                        rw,
                                        rh,
                                    )
                                {
                                    let entry = secondary_seqs.entry(mon_idx).or_insert(0);
                                    *entry = entry.wrapping_add(1);
                                    sub_permit.send(DirectRdpEvent::MonitorFrame {
                                        monitor_index: mon_idx,
                                        frame: Arc::new(RgbaFrame {
                                            width: rw,
                                            height: rh,
                                            data: Arc::new(cropped),
                                            seq: *entry,
                                        }),
                                    });
                                }
                            }
                        }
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
                            ActiveStageOutput::MonitorLayout(server_monitors) => {
                                if let Some(next_layout) = RdpMonitorLayoutPlan::from_gcc_monitors(
                                    &server_monitors,
                                    u32::from(width),
                                    u32::from(height),
                                ) {
                                    pending_layout = None;
                                    if next_layout != active_layout {
                                        active_layout = next_layout;
                                        if !active_layout
                                            .monitors
                                            .iter()
                                            .any(|m| m.index == active_monitor)
                                        {
                                            active_monitor = active_layout
                                                .monitors
                                                .iter()
                                                .find(|m| m.primary)
                                                .map(|m| m.index)
                                                .unwrap_or(0);
                                        }
                                        subscribed_monitors.retain(|m| {
                                            active_layout.monitors.iter().any(|am| am.index == *m)
                                        });
                                        frame_dirty = true;
                                        let (mon_w, mon_h) = active_layout
                                            .monitor_fb_rect(active_monitor)
                                            .map(|(_, _, mw, mh)| (mw, mh))
                                            .unwrap_or((u32::from(width), u32::from(height)));
                                        if ev_tx
                                            .send(DirectRdpEvent::MonitorsChanged {
                                                monitors: active_layout.monitors.clone(),
                                                active_monitor,
                                                width: mon_w,
                                                height: mon_h,
                                            })
                                            .await
                                            .is_err()
                                        {
                                            break 'session;
                                        }
                                    }
                                }
                            }
                            ActiveStageOutput::DeactivateAll => {
                                tracing::info!("Direct RDP received DeactivateAll — running reactivation...");
                                let _ = input_db.release_all();
                                last_mouse_mask = 0;
                                held_shortcut_mods.clear();
                                held_shift_mods.clear();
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
                                    let server_layout = seq.monitor_layout();
                                    if desktop_size.width != width
                                        || desktop_size.height != height
                                        || pending_layout.is_some()
                                        || server_layout.is_some()
                                    {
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

                                        let planned_opt = pending_layout.take();
                                        let next_layout = server_layout
                                            .as_ref()
                                            .and_then(|ml| {
                                                RdpMonitorLayoutPlan::from_gcc_monitors(
                                                    &ml.monitors,
                                                    u32::from(width),
                                                    u32::from(height),
                                                )
                                            })
                                            .unwrap_or_else(|| {
                                                if let Some(planned) = planned_opt
                                                    && planned.virtual_width == u32::from(width)
                                                    && planned.virtual_height == u32::from(height)
                                                {
                                                    planned
                                                } else if active_layout.virtual_width
                                                    == u32::from(width)
                                                    && active_layout.virtual_height
                                                        == u32::from(height)
                                                {
                                                    active_layout.clone()
                                                } else {
                                                    RdpMonitorLayoutPlan::from_single_actual(
                                                        u32::from(width),
                                                        u32::from(height),
                                                    )
                                                }
                                            });
                                        active_layout = next_layout;
                                        if !active_layout
                                            .monitors
                                            .iter()
                                            .any(|m| m.index == active_monitor)
                                        {
                                            active_monitor = active_layout
                                                .monitors
                                                .iter()
                                                .find(|m| m.primary)
                                                .map(|m| m.index)
                                                .unwrap_or(0);
                                        }
                                        subscribed_monitors.retain(|m| {
                                            active_layout.monitors.iter().any(|am| am.index == *m)
                                        });
                                        let (mon_w, mon_h) = active_layout
                                            .monitor_fb_rect(active_monitor)
                                            .map(|(_, _, mw, mh)| (mw, mh))
                                            .unwrap_or((u32::from(width), u32::from(height)));
                                        if ev_tx
                                            .send(DirectRdpEvent::MonitorsChanged {
                                                monitors: active_layout.monitors.clone(),
                                                active_monitor,
                                                width: mon_w,
                                                height: mon_h,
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
                        let (vx, vy) =
                            translate_rdp_monitor_mouse(&active_layout, active_monitor, x, y);
                        let mut ops = Vec::with_capacity(4);
                        ops.push(Operation::MouseMove(MousePosition { x: vx, y: vy }));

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
                    RdpOutbound::MonitorMouse {
                        monitor_index,
                        x,
                        y,
                        mask,
                        delta_y,
                        delta_x,
                    } => {
                        let (vx, vy) =
                            translate_rdp_monitor_mouse(&active_layout, monitor_index, x, y);
                        let mut ops = Vec::with_capacity(6);
                        ops.push(Operation::MouseMove(MousePosition { x: vx, y: vy }));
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
                        if delta_y != 0 {
                            ops.push(Operation::WheelRotations(WheelRotations {
                                is_vertical: true,
                                rotation_units: delta_y.clamp(-255, 255),
                            }));
                        }
                        if delta_x != 0 {
                            ops.push(Operation::WheelRotations(WheelRotations {
                                is_vertical: false,
                                rotation_units: delta_x.clamp(-255, 255),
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
                        let ops = map_rdp_key_operations(
                            pressed,
                            keysym,
                            &mut held_shortcut_mods,
                            &mut held_shift_mods,
                            &mut active_unicode_keys,
                        );

                        if !ops.is_empty() {
                            let events = input_db.apply(ops);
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
                        let formats = {
                            let mut guard = local_clipboard
                                .lock()
                                .unwrap_or_else(|e| e.into_inner());
                            *guard = LocalRdpClipboard::Text(text);
                            build_local_clip_formats(&guard)
                        };
                        if clip_fifo.ready {
                            clip_fifo.pending_local_clipboard = false;
                            if let Some(cliprdr) = active_stage
                                .get_svc_processor_mut::<BoundedCliprdrSvc>()
                                && let Ok(msgs) = cliprdr.initiate_copy(&formats)
                                && let Ok(frame) = active_stage.process_svc_processor_messages(msgs)
                                && !frame.is_empty()
                                && tls_framed.write_all(&frame).await.is_err()
                            {
                                break 'session;
                            }
                        } else {
                            clip_fifo.pending_local_clipboard = true;
                        }
                    }
                    RdpOutbound::ClipboardImage(img) => {
                        let formats = {
                            let mut guard = local_clipboard
                                .lock()
                                .unwrap_or_else(|e| e.into_inner());
                            *guard = LocalRdpClipboard::Image(img);
                            build_local_clip_formats(&guard)
                        };
                        if clip_fifo.ready {
                            clip_fifo.pending_local_clipboard = false;
                            if let Some(cliprdr) = active_stage
                                .get_svc_processor_mut::<BoundedCliprdrSvc>()
                                && let Ok(msgs) = cliprdr.initiate_copy(&formats)
                                && let Ok(frame) = active_stage.process_svc_processor_messages(msgs)
                                && !frame.is_empty()
                                && tls_framed.write_all(&frame).await.is_err()
                            {
                                break 'session;
                            }
                        } else {
                            clip_fifo.pending_local_clipboard = true;
                        }
                    }
                    RdpOutbound::Resize { width: req_w, height: req_h } => {
                        // MS-RDPEDISP requires even width >= 200 and height >= 200
                        let adj_w = req_w.clamp(200, 4096) & !1;
                        let adj_h = req_h.clamp(200, 4096);
                        if let Some(Ok(frame)) = active_stage.encode_resize(adj_w, adj_h, None, None)
                            && !frame.is_empty()
                        {
                            pending_layout = Some(RdpMonitorLayoutPlan::single(adj_w, adj_h));
                            if tls_framed.write_all(&frame).await.is_err() {
                                break 'session;
                            }
                        }
                    }
                    RdpOutbound::SelectMonitor(idx) => {
                        if let Some((_, _, mw, mh)) = active_layout.monitor_fb_rect(idx) {
                            active_monitor = idx;
                            frame_dirty = true;
                            if ev_tx
                                .send(DirectRdpEvent::MonitorsChanged {
                                    monitors: active_layout.monitors.clone(),
                                    active_monitor,
                                    width: mw,
                                    height: mh,
                                })
                                .await
                                .is_err()
                            {
                                break 'session;
                            }
                        }
                    }
                    RdpOutbound::SubscribeMonitors(monitors) => {
                        subscribed_monitors = monitors
                            .into_iter()
                            .filter(|m| active_layout.monitors.iter().any(|am| am.index == *m))
                            .take(MAX_RDP_MONITORS)
                            .collect();
                        if !subscribed_monitors.is_empty() {
                            frame_dirty = true;
                        }
                    }
                    RdpOutbound::SetMonitorLayout(preset) => {
                        let plan = tokio::task::spawn_blocking(move || {
                            build_rdp_monitor_layout(preset, base_w, base_h, None)
                        })
                        .await
                        .ok();
                        if let Some(plan) = plan
                            && let Ok(raw_disp_layout) = plan.to_display_control_layout()
                        {
                            let fitted_disp = match active_stage.display_control_capabilities() {
                                Some(caps) => raw_disp_layout
                                    .fit_to_capabilities(&caps)
                                    .unwrap_or(raw_disp_layout),
                                None => raw_disp_layout,
                            };
                            let fitted_plan =
                                RdpMonitorLayoutPlan::from_display_control_layout(&fitted_disp)
                                    .unwrap_or(plan);
                            if let Some(Ok(frame)) =
                                active_stage.encode_monitor_layout(&fitted_disp)
                                && !frame.is_empty()
                            {
                                pending_layout = Some(fitted_plan);
                                if tls_framed.write_all(&frame).await.is_err() {
                                    break 'session;
                                }
                            }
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
                        let (should_advertise, deferred_paste) = clip_fifo.on_ready();
                        if should_advertise {
                            let formats = {
                                let guard = local_clipboard
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner());
                                build_local_clip_formats(&guard)
                            };
                            if !formats.is_empty()
                                && let Some(cliprdr) = active_stage
                                    .get_svc_processor_mut::<BoundedCliprdrSvc>()
                                && let Ok(msgs) = cliprdr.initiate_copy(&formats)
                                && let Ok(frame) = active_stage.process_svc_processor_messages(msgs)
                                && !frame.is_empty()
                                && tls_framed.write_all(&frame).await.is_err()
                            {
                                break 'session;
                            }
                        }
                        if let Some((fmt_id, kind)) = deferred_paste
                            && let Some(cliprdr) =
                                active_stage.get_svc_processor_mut::<BoundedCliprdrSvc>()
                        {
                            suppress_sync_paste_err.store(true, Ordering::Release);
                            let res = cliprdr.initiate_paste_if_nonempty(fmt_id);
                            suppress_sync_paste_err.store(false, Ordering::Release);
                            if let Ok(Some(msgs)) = res
                                && let Ok(frame) = active_stage.process_svc_processor_messages(msgs)
                                && !frame.is_empty()
                            {
                                clip_fifo.record_paste_sent(kind);
                                if tls_framed.write_all(&frame).await.is_err() {
                                    break 'session;
                                }
                            }
                        }
                    }
                    ClipCmd::AdvertiseLocal => {
                        let formats = {
                            let guard = local_clipboard
                                .lock()
                                .unwrap_or_else(|e| e.into_inner());
                            build_local_clip_formats(&guard)
                        };
                        if !formats.is_empty() {
                            clip_fifo.pending_local_clipboard = false;
                        }
                        if let Some(cliprdr) = active_stage
                            .get_svc_processor_mut::<BoundedCliprdrSvc>()
                            && let Ok(msgs) = cliprdr.initiate_copy(&formats)
                            && let Ok(frame) = active_stage.process_svc_processor_messages(msgs)
                            && !frame.is_empty()
                            && tls_framed.write_all(&frame).await.is_err()
                        {
                            break 'session;
                        }
                    }
                    ClipCmd::RemoteCopyAvailable { format_id, kind } => {
                        if let Some((fmt_id, req_kind)) = clip_fifo.on_remote_copy(format_id, kind)
                            && let Some(cliprdr) =
                                active_stage.get_svc_processor_mut::<BoundedCliprdrSvc>()
                        {
                            suppress_sync_paste_err.store(true, Ordering::Release);
                            let res = cliprdr.initiate_paste_if_nonempty(fmt_id);
                            suppress_sync_paste_err.store(false, Ordering::Release);
                            if let Ok(Some(msgs)) = res
                                && let Ok(frame) = active_stage.process_svc_processor_messages(msgs)
                                && !frame.is_empty()
                            {
                                clip_fifo.record_paste_sent(req_kind);
                                if tls_framed.write_all(&frame).await.is_err() {
                                    break 'session;
                                }
                            }
                        }
                    }
                    ClipCmd::RemoteFormatDataResponse(raw_opt) => {
                        match clip_fifo.on_remote_format_data_response(raw_opt.as_deref()) {
                            Some(RemoteClipAction::Text(text)) => {
                                if ev_tx.send(DirectRdpEvent::Clipboard(text)).await.is_err() {
                                    break 'session;
                                }
                            }
                            Some(RemoteClipAction::Image { is_png, bytes }) => {
                                if let Ok(permit) = clip_decode_sem.clone().try_acquire_owned() {
                                    let tx = clip_decoded_img_tx.clone();
                                    tokio::task::spawn_blocking(move || {
                                        let _permit = permit;
                                        let decoded = if is_png {
                                            decode_raw_png_to_clipboard_image(&bytes)
                                        } else {
                                            decode_dib_to_clipboard_png(&bytes)
                                        };
                                        match decoded {
                                            Ok(img) => {
                                                let _ = tx.blocking_send(img);
                                            }
                                            Err(err) => {
                                                tracing::debug!(
                                                    "Ignored invalid remote RDP clipboard image: {err}"
                                                );
                                            }
                                        }
                                    });
                                }
                            }
                            None => {}
                        }
                    }
                    ClipCmd::RespondFormatData(fmt_id) => {
                        clip_fifo.enqueue_format_data_request(fmt_id);
                        let snapshot = local_clipboard
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .clone();
                        while let Some(step) = clip_fifo.pop_next_format_data_step(&snapshot) {
                            match step {
                                FormatDataRequestStep::Immediate(response) => {
                                    if let Some(cliprdr) = active_stage
                                        .get_svc_processor_mut::<BoundedCliprdrSvc>()
                                        && let Ok(msgs) = cliprdr.submit_format_data(response)
                                        && let Ok(frame) =
                                            active_stage.process_svc_processor_messages(msgs)
                                        && !frame.is_empty()
                                        && tls_framed.write_all(&frame).await.is_err()
                                    {
                                        break 'session;
                                    }
                                }
                                FormatDataRequestStep::SpawnDibEncode { image, v5 } => {
                                    let tx = clip_encoded_rsp_tx.clone();
                                    tokio::task::spawn_blocking(move || {
                                        let rsp = match encode_clipboard_png_to_dib(&image, v5) {
                                            Ok(dib) => OwnedFormatDataResponse::new_data(dib),
                                            Err(err) => {
                                                tracing::debug!(
                                                    "Failed encoding RDP clipboard DIB: {err}"
                                                );
                                                OwnedFormatDataResponse::new_error()
                                            }
                                        };
                                        let _ = tx.blocking_send(rsp);
                                    });
                                    break;
                                }
                            }
                        }
                    }
                }
            }

            Some(encoded_rsp) = clip_encoded_rsp_rx.recv() => {
                if let Some(cliprdr) = active_stage
                    .get_svc_processor_mut::<BoundedCliprdrSvc>()
                    && let Ok(msgs) = cliprdr.submit_format_data(encoded_rsp)
                    && let Ok(frame) = active_stage.process_svc_processor_messages(msgs)
                    && !frame.is_empty()
                    && tls_framed.write_all(&frame).await.is_err()
                {
                    break 'session;
                }
                clip_fifo.finish_dib_encode();
                // Drain any queued FormatDataRequests in strict [MS-RDPECLIP] 3.1.5.4.2 FIFO order.
                let snapshot = local_clipboard
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone();
                while let Some(step) = clip_fifo.pop_next_format_data_step(&snapshot) {
                    match step {
                        FormatDataRequestStep::Immediate(response) => {
                            if let Some(cliprdr) =
                                active_stage.get_svc_processor_mut::<BoundedCliprdrSvc>()
                                && let Ok(msgs) = cliprdr.submit_format_data(response)
                                && let Ok(frame) = active_stage.process_svc_processor_messages(msgs)
                                && !frame.is_empty()
                                && tls_framed.write_all(&frame).await.is_err()
                            {
                                break 'session;
                            }
                        }
                        FormatDataRequestStep::SpawnDibEncode { image, v5 } => {
                            let tx = clip_encoded_rsp_tx.clone();
                            tokio::task::spawn_blocking(move || {
                                let rsp = match encode_clipboard_png_to_dib(&image, v5) {
                                    Ok(dib) => OwnedFormatDataResponse::new_data(dib),
                                    Err(err) => {
                                        tracing::debug!(
                                            "Failed encoding RDP clipboard DIB: {err}"
                                        );
                                        OwnedFormatDataResponse::new_error()
                                    }
                                };
                                let _ = tx.blocking_send(rsp);
                            });
                            break;
                        }
                    }
                }
            }

            Some(decoded_img) = clip_decoded_img_rx.recv() => {
                if ev_tx
                    .send(DirectRdpEvent::ClipboardImage(decoded_img))
                    .await
                    .is_err()
                {
                    break 'session;
                }
            }

            Some(()) = rdpdr_wake_rx.recv(), if rdp_drive_enabled => {
                if let Some(rdpdr) = active_stage.get_svc_processor_mut::<BoundedRdpdrSvc>()
                    && let Ok(msgs) = rdpdr.poll_deferred_messages()
                    && !msgs.is_empty()
                {
                    match active_stage.process_svc_processor_messages(
                        SvcProcessorMessages::<BoundedRdpdrSvc>::new(msgs),
                    ) {
                        Ok(frame) if !frame.is_empty() => {
                            if tls_framed.write_all(&frame).await.is_err() {
                                break 'session;
                            }
                        }
                        Ok(_) => {}
                        Err(err) => {
                            tracing::warn!("Failed encoding deferred RDPDR completion frame: {err}");
                        }
                    }
                }
            }

            Some(activity) = rdpdr_act_rx.recv(), if rdp_drive_enabled => {
                let _ = ev_tx.try_send(DirectRdpEvent::DriveActivity(activity));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rdp_monitor_layout_presets_negative_left_coords_cropping_and_mouse_translation() {
        // 1. Dual 1080p preset
        let dual = build_rdp_monitor_layout(RdpMonitorLayoutPreset::Dual1080p, 1920, 1080, None);
        assert_eq!(dual.monitors.len(), 2);
        assert_eq!((dual.virtual_width, dual.virtual_height), (3840, 1080));
        assert_eq!(dual.monitor_fb_rect(0), Some((0, 0, 1920, 1080)));
        assert_eq!(dual.monitor_fb_rect(1), Some((1920, 0, 1920, 1080)));
        assert_eq!(translate_rdp_monitor_mouse(&dual, 0, 100, 200), (100, 200));
        assert_eq!(translate_rdp_monitor_mouse(&dual, 1, 100, 200), (2020, 200));
        let (gcc, ext) = dual.to_gcc_monitor_data();
        assert_eq!(gcc.monitors.len(), 2);
        assert_eq!(ext.extended_monitors_info.len(), 2);
        // Inclusive MS-RDPBCGR bounds: right = left + w - 1, bottom = top + h - 1
        assert_eq!(
            (gcc.monitors[0].left, gcc.monitors[0].right, gcc.monitors[0].bottom),
            (0, 1919, 1079)
        );
        assert_eq!(
            (gcc.monitors[1].left, gcc.monitors[1].right, gcc.monitors[1].bottom),
            (1920, 3839, 1079)
        );
        assert!(dual.to_display_control_layout().is_ok());

        // 2. MatchLocal with a secondary monitor positioned to the LEFT (negative x = -1280)
        let local_neg = vec![
            MonitorInfo {
                index: 0,
                name: "Left".into(),
                width: 1280,
                height: 720,
                x: -1280,
                y: 0,
                primary: false,
                hdr: false,
            },
            MonitorInfo {
                index: 1,
                name: "Primary".into(),
                width: 1920,
                height: 1080,
                x: 0,
                y: 0,
                primary: true,
                hdr: false,
            },
        ];
        let plan = build_rdp_monitor_layout(
            RdpMonitorLayoutPreset::MatchLocal,
            1920,
            1080,
            Some(&local_neg),
        );
        assert_eq!(plan.monitors.len(), 2);
        assert!(plan.monitors[0].primary);
        assert_eq!((plan.monitors[0].x, plan.monitors[0].y), (0, 0));
        assert_eq!((plan.monitors[1].x, plan.monitors[1].y), (-1280, 0));
        assert_eq!((plan.virtual_origin_x, plan.virtual_origin_y), (-1280, 0));
        assert_eq!((plan.virtual_width, plan.virtual_height), (3200, 1080));
        // Primary sits at fb_x=1280 inside virtual framebuffer; left monitor sits at fb_x=0!
        assert_eq!(plan.monitor_fb_rect(0), Some((1280, 0, 1920, 1080)));
        assert_eq!(plan.monitor_fb_rect(1), Some((0, 0, 1280, 720)));
        assert_eq!(translate_rdp_monitor_mouse(&plan, 0, 50, 60), (1330, 60));
        assert_eq!(translate_rdp_monitor_mouse(&plan, 1, 50, 60), (50, 60));
        assert!(plan.to_display_control_layout().is_ok());

        // 3. MatchLocal exceeding 7680px width scales down & stays strictly within 7680x4320
        let ultra: Vec<MonitorInfo> = (0..4)
            .map(|i| MonitorInfo {
                index: i,
                name: format!("4K-{i}"),
                width: 3840,
                height: 2160,
                x: (i as i32) * 3840,
                y: 0,
                primary: i == 0,
                hdr: false,
            })
            .collect();
        let clamped = build_rdp_monitor_layout(
            RdpMonitorLayoutPreset::MatchLocal,
            1920,
            1080,
            Some(&ultra),
        );
        assert!(clamped.virtual_width <= u32::from(MAX_RDP_WIDTH));
        assert!(clamped.virtual_height <= u32::from(MAX_RDP_HEIGHT));
        for m in &clamped.monitors {
            assert_eq!(m.width % 2, 0);
            assert!(m.width >= 200 && m.height >= 200);
        }
        assert!(clamped.to_display_control_layout().is_ok());

        // 4. RGBA sub-rect cropping extracts exact pixel values
        let mut virtual_fb = vec![0u8; 4 * 2 * 4];
        // Left 2x2 red, right 2x2 blue
        for y in 0..2usize {
            for x in 0..4usize {
                let off = (y * 4 + x) * 4;
                if x < 2 {
                    virtual_fb[off..off + 4].copy_from_slice(&[255, 0, 0, 255]);
                } else {
                    virtual_fb[off..off + 4].copy_from_slice(&[0, 0, 255, 255]);
                }
            }
        }
        let left_crop = crop_rgba_subrect(&virtual_fb, 4, 2, 0, 0, 2, 2).unwrap();
        let right_crop = crop_rgba_subrect(&virtual_fb, 4, 2, 2, 0, 2, 2).unwrap();
        assert_eq!(&left_crop[0..4], &[255, 0, 0, 255]);
        assert_eq!(&right_crop[0..4], &[0, 0, 255, 255]);
        assert!(crop_rgba_subrect(&virtual_fb, 4, 2, 3, 0, 2, 2).is_none());
    }

    #[test]
    fn cliprdr_backend_prefers_text_then_png_then_dibv5_then_dib_and_enforces_fifo() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let mut backend = AgentCliprdrBackend {
            cmd_tx: tx,
            suppress_sync_paste_err: Arc::new(AtomicBool::new(false)),
        };

        // 1. Format preference: PNG > CF_DIBV5 > CF_DIB when image-only
        backend.on_remote_copy(&[
            ClipboardFormat::new(ClipboardFormatId::CF_DIB),
            ClipboardFormat::new(ClipboardFormatId(0xC042))
                .with_name(ClipboardFormatName::new_static("PNG")),
            ClipboardFormat::new(ClipboardFormatId::CF_DIBV5),
        ]);
        match rx.try_recv().unwrap() {
            ClipCmd::RemoteCopyAvailable { format_id, kind } => {
                assert_eq!(format_id, ClipboardFormatId(0xC042));
                assert_eq!(kind, RequestedClipKind::Png);
            }
            other => panic!("expected RemoteCopyAvailable(0xC042, Png), got {other:?}"),
        }

        // DIBV5 preferred over DIB when PNG is absent
        backend.on_remote_copy(&[
            ClipboardFormat::new(ClipboardFormatId::CF_DIB),
            ClipboardFormat::new(ClipboardFormatId::CF_DIBV5),
        ]);
        match rx.try_recv().unwrap() {
            ClipCmd::RemoteCopyAvailable { format_id, kind } => {
                assert_eq!(format_id, ClipboardFormatId::CF_DIBV5);
                assert_eq!(kind, RequestedClipKind::Dib);
            }
            other => panic!("expected RemoteCopyAvailable(CF_DIBV5, Dib), got {other:?}"),
        }

        // 2. Pre-Ready remote FormatList does NOT desync FIFO; deferred paste runs once Ready fires
        let mut fifo = RdpClipFifoState::default();
        assert!(fifo
            .on_remote_copy(ClipboardFormatId::CF_UNICODETEXT, RequestedClipKind::UnicodeText)
            .is_none());
        assert!(fifo.in_flight_remote_pastes.is_empty());
        let (_, deferred) = fifo.on_ready();
        assert_eq!(
            deferred,
            Some((
                ClipboardFormatId::CF_UNICODETEXT,
                RequestedClipKind::UnicodeText
            ))
        );
        // Simulate wire initiate_paste succeeding for deferred text, then PNG
        fifo.record_paste_sent(RequestedClipKind::UnicodeText);
        assert_eq!(
            fifo.on_remote_copy(ClipboardFormatId(0xC042), RequestedClipKind::Png),
            Some((ClipboardFormatId(0xC042), RequestedClipKind::Png))
        );
        fifo.record_paste_sent(RequestedClipKind::Png);
        // Error response for first request pops Text cleanly without misaligning second PNG response
        assert_eq!(fifo.on_remote_format_data_response(None), None);
        assert_eq!(
            fifo.on_remote_format_data_response(Some(&[0x89, b'P', b'N', b'G'])),
            Some(RemoteClipAction::Image {
                is_png: true,
                bytes: vec![0x89, b'P', b'N', b'G'],
            })
        );

        // 3. Server FormatDataRequest FIFO: DIBV5 (async) followed by PNG (sync) MUST wait until
        //    DIBV5 finishes before PNG response is submitted ([MS-RDPECLIP] 3.1.5.4.2).
        let dummy = Arc::new(NativeClipboardImage {
            width: 1,
            height: 1,
            png_bytes: vec![0x89, b'P', b'N', b'G'],
        });
        let local = LocalRdpClipboard::Image(dummy);
        let fmts = build_local_clip_formats(&local);
        assert_eq!(fmts.len(), 3);
        assert_eq!(fmts[0].id, RDP_CLIP_FMT_PNG_ID);
        assert_eq!(fmts[1].id, ClipboardFormatId::CF_DIBV5);
        assert_eq!(fmts[2].id, ClipboardFormatId::CF_DIB);

        fifo.enqueue_format_data_request(ClipboardFormatId::CF_DIBV5);
        fifo.enqueue_format_data_request(RDP_CLIP_FMT_PNG_ID);
        assert!(matches!(
            fifo.pop_next_format_data_step(&local),
            Some(FormatDataRequestStep::SpawnDibEncode { v5: true, .. })
        ));
        // While DIBV5 encode is in flight, PNG MUST stay queued (cannot overtake!)
        assert!(fifo.pop_next_format_data_step(&local).is_none());
        fifo.finish_dib_encode();
        match fifo.pop_next_format_data_step(&local) {
            Some(FormatDataRequestStep::Immediate(rsp)) => {
                assert!(!rsp.is_error());
                assert_eq!(rsp.data(), &[0x89, b'P', b'N', b'G']);
            }
            _ => panic!("expected queued PNG response after DIBV5 completion"),
        }

        // 4. Server-reported MonitorLayoutPdu adoption (`from_gcc_monitors`)
        let dual = build_rdp_monitor_layout(RdpMonitorLayoutPreset::Dual1080p, 1920, 1080, None);
        let (gcc, _) = dual.to_gcc_monitor_data();
        let adopted = RdpMonitorLayoutPlan::from_gcc_monitors(&gcc.monitors, 3840, 1080)
            .expect("adopt valid server MonitorLayoutPdu");
        assert_eq!(adopted, dual);
        // Mismatched desktop size is rejected cleanly
        assert!(RdpMonitorLayoutPlan::from_gcc_monitors(&gcc.monitors, 1920, 1080).is_none());

        // 5. Direct RDP key mapping: Space, modifiers, special keys, and shortcut chords emit
        //    hardware Scancodes, while printable letters/digits/Unicode stay on UnicodeKeyPressed
        //    so non-QWERTY remote layouts (AZERTY/QWERTZ/Dvorak) stay 100% accurate, and
        //    transitioning into a shortcut releases any active Unicode key before pressing scancode.
        let mut shortcuts = HashSet::new();
        let mut shifts = HashSet::new();
        let mut unicodes = HashMap::new();
        let ops =
            map_rdp_key_operations(true, b'a' as u32, &mut shortcuts, &mut shifts, &mut unicodes);
        assert!(matches!(ops.as_slice(), [Operation::UnicodeKeyPressed('a')]));
        let ops =
            map_rdp_key_operations(false, b'a' as u32, &mut shortcuts, &mut shifts, &mut unicodes);
        assert!(matches!(ops.as_slice(), [Operation::UnicodeKeyReleased('a')]));
        let ops = map_rdp_key_operations(true, 0x0020, &mut shortcuts, &mut shifts, &mut unicodes);
        assert!(matches!(
            ops.as_slice(),
            [Operation::KeyPressed(sc)] if *sc == Scancode::from_u8(false, 0x39)
        ));
        let ops =
            map_rdp_key_operations(true, b'W' as u32, &mut shortcuts, &mut shifts, &mut unicodes);
        assert!(matches!(ops.as_slice(), [Operation::UnicodeKeyPressed('W')]));
        // Pressing Ctrl while 'W' is active then pressing 'w' cleanly releases Unicode 'W' first!
        let ops = map_rdp_key_operations(true, 0xFFE3, &mut shortcuts, &mut shifts, &mut unicodes);
        assert!(matches!(
            ops.as_slice(),
            [Operation::KeyPressed(sc)] if *sc == Scancode::from_u8(false, 0x1D)
        ));
        let ops =
            map_rdp_key_operations(true, b'w' as u32, &mut shortcuts, &mut shifts, &mut unicodes);
        assert!(matches!(
            ops.as_slice(),
            [Operation::UnicodeKeyReleased('W'), Operation::KeyPressed(sc)]
                if *sc == Scancode::from_u8(false, 0x11)
        ));
        let ops = map_rdp_key_operations(false, 0xFFE3, &mut shortcuts, &mut shifts, &mut unicodes);
        assert!(matches!(
            ops.as_slice(),
            [Operation::KeyReleased(sc)] if *sc == Scancode::from_u8(false, 0x1D)
        ));
        let ops =
            map_rdp_key_operations(true, 'é' as u32, &mut shortcuts, &mut shifts, &mut unicodes);
        assert!(matches!(ops.as_slice(), [Operation::UnicodeKeyPressed('é')]));
    }
}
