use crate::desktop::hdr::HdrToneMapOperator;
use crate::desktop::ui_tree::{
    MAX_NATIVE_UI_REQUEST_BYTES, MAX_NATIVE_UI_RESPONSE_BYTES, UiTreeRequestPayload,
    UiTreeResponsePayload,
};
use crate::types::{MonitorInfo, RemoteWindowInfo, ScreenRegion};
use hmac::{Hmac, Mac};
use image::codecs::jpeg::JpegEncoder;
use image::{ColorType, ImageEncoder};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, SignatureScheme};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::Cursor;
use std::path::Path;
use std::sync::Arc;
use subtle::ConstantTimeEq;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use zune_jpeg::JpegDecoder;
use zune_jpeg::zune_core::bytestream::ZCursor;
use zune_jpeg::zune_core::colorspace::ColorSpace;
use zune_jpeg::zune_core::options::DecoderOptions;

pub const NATIVE_DEFAULT_PORT: u16 = 4685;
pub const NATIVE_PROTOCOL_VERSION: u16 = 2;
pub const MAX_NATIVE_PACKET_BYTES: usize = 32 * 1024 * 1024;
pub const MAX_PREAUTH_PACKET_BYTES: usize = 8 * 1024;
pub const MAX_NATIVE_FILE_BYTES: usize = 25 * 1024 * 1024;
/// Maximum file size supported by Versyx Native v2 chunked bidirectional transfers (`2 GiB`).
pub const MAX_CHUNKED_FILE_BYTES: u64 = 2 * 1024 * 1024 * 1024;
/// Streaming chunk size (`256 KiB`) small enough to keep 60 FPS video, audio, and input responsive.
pub const FILE_CHUNK_SIZE: usize = 256 * 1024;
/// Hard wire cap on any single `0x1E FileChunkData` / `0x2F FileChunkUpload` data slice.
pub const MAX_FILE_CHUNK_BYTES: usize = 256 * 1024;
/// Maximum remote file entries returned in a single `0x1D FileListResponse`.
pub const MAX_REMOTE_FILE_LIST_ENTRIES: usize = 256;
/// Maximum concurrent active chunked file transfers per authenticated client connection.
pub const MAX_CONCURRENT_FILE_TRANSFERS: usize = 2;
/// Maximum JSON bytes permitted in `0x1D FileListResponse`.
pub const MAX_FILE_LIST_RESPONSE_BYTES: usize = 64 * 1024;
/// Maximum JSON bytes permitted in `0x1F FileTransferEvent`.
pub const MAX_FILE_TRANSFER_EVENT_BYTES: usize = 4 * 1024;
/// Maximum JSON bytes permitted in `0x2D FileListRequest`.
pub const MAX_FILE_LIST_REQUEST_BYTES: usize = 256;
/// Maximum JSON bytes permitted in `0x2E FileTransferBegin` (v2 + optional relative_path / remote_dir / resume metadata).
pub const MAX_FILE_TRANSFER_BEGIN_BYTES: usize = 4 * 1024;
/// Maximum JSON bytes permitted in `0x30 FileTransferCancel`.
pub const MAX_FILE_TRANSFER_CANCEL_BYTES: usize = 512;
/// Maximum path depth (segments) permitted in a recursive relative transfer path (`folder/sub/file`).
pub const MAX_RELATIVE_PATH_DEPTH: usize = 16;
/// Maximum UTF-8 byte length permitted in a normalized recursive relative transfer path.
pub const MAX_RELATIVE_PATH_BYTES: usize = 512;
/// Maximum characters permitted in a remote file browser path.
pub const MAX_REMOTE_BROWSE_PATH_CHARS: usize = 512;
/// Maximum directory entries returned in a single `0x4B FileBrowserResponse` (`ListDir`).
pub const MAX_BROWSE_ENTRIES: usize = 512;
/// Maximum files permitted in a single recursive folder transfer (`WalkFolder` / upload).
pub const MAX_WALK_FOLDER_FILES: usize = 2_000;
/// Maximum file entries returned per paginated `WalkFolder` response page.
pub const MAX_WALK_FOLDER_PAGE_ENTRIES: usize = 256;
/// Maximum aggregate byte size permitted for a single recursive folder transfer (`4 GiB`).
pub const MAX_WALK_FOLDER_TOTAL_BYTES: u64 = 4 * 1024 * 1024 * 1024;
/// Maximum JSON bytes permitted in `0x3B ShellControl`.
pub const MAX_SHELL_CONTROL_BYTES: usize = 1024;
/// Maximum raw VT/UTF-8 bytes carried in a single `0x3C ShellInput` or `0x49 ShellOutput` frame.
pub const MAX_SHELL_IO_BYTES: usize = 16 * 1024;
/// Maximum JSON bytes permitted in `0x4A ShellEvent`.
pub const MAX_SHELL_EVENT_BYTES: usize = 1024;
/// Maximum JSON bytes permitted in `0x3D FileBrowserRequest`.
pub const MAX_FILE_BROWSER_REQUEST_BYTES: usize = 4 * 1024;
/// Maximum JSON bytes permitted in `0x4B FileBrowserResponse`.
pub const MAX_FILE_BROWSER_RESPONSE_BYTES: usize = 128 * 1024;
/// Clamped ConPTY terminal column bounds.
pub const SHELL_MIN_COLS: u16 = 20;
pub const SHELL_MAX_COLS: u16 = 300;
/// Clamped ConPTY terminal row bounds.
pub const SHELL_MIN_ROWS: u16 = 5;
pub const SHELL_MAX_ROWS: u16 = 120;
/// Maximum simultaneous remote ConPTY shells per connected client.
pub const MAX_CONCURRENT_SHELLS_PER_CLIENT: usize = 2;
/// Maximum simultaneous remote ConPTY shells globally across the host.
pub const MAX_CONCURRENT_SHELLS_GLOBAL: usize = 4;
/// Filename prefix/suffix for resumable partial transfer staging files (deterministic, non-user text).
pub const RESUME_PART_FILE_PREFIX: &str = ".vxd-resume-";
pub const RESUME_PART_FILE_SUFFIX: &str = ".part";
pub const MAX_NATIVE_CLIPBOARD_BYTES: usize = 1024 * 1024;
/// Maximum JSON bytes permitted in a single `0x18 HostTelemetry` packet.
pub const MAX_NATIVE_TELEMETRY_BYTES: usize = 1024;
/// Maximum JSON bytes permitted in a single `0x2A HostUpdateRequest` packet.
pub const MAX_NATIVE_HOST_UPDATE_REQUEST_BYTES: usize = 512;
/// Hard cap on simultaneous subscribed remote displays per TLS connection.
pub const MAX_SUBSCRIBED_MONITORS: usize = 4;
/// Hard cap on `0x2B SubscribeMonitors` JSON payload bytes.
pub const MAX_SUBSCRIBE_MONITORS_PACKET_BYTES: usize = 256;
/// Maximum JSON bytes permitted in a single `0x1B HostUpdateStatus` packet.
pub const MAX_NATIVE_HOST_UPDATE_STATUS_BYTES: usize = 4 * 1024;
/// Maximum JSON bytes permitted in a single `0x31 PowerActionRequest` packet.
pub const MAX_POWER_ACTION_REQUEST_BYTES: usize = 256;
/// Maximum JSON bytes permitted in a single `0x40 PowerActionResult` packet.
pub const MAX_POWER_ACTION_RESULT_BYTES: usize = 1024;
/// Maximum JSON bytes permitted in a single `0x32 DisplayModeRequest` packet.
pub const MAX_DISPLAY_MODE_REQUEST_BYTES: usize = 512;
/// Maximum JSON bytes permitted in a single `0x42 DisplayModeResponse` packet.
pub const MAX_DISPLAY_MODE_RESPONSE_BYTES: usize = 8 * 1024;
/// Maximum JSON bytes permitted in a single `0x33 PrivacyCurtainRequest` packet.
pub const MAX_PRIVACY_CURTAIN_REQUEST_BYTES: usize = 128;
/// Maximum JSON bytes permitted in a single `0x41 AuthPending` packet.
pub const MAX_AUTH_PENDING_BYTES: usize = 256;
/// Maximum JSON bytes permitted in a single `0x43 PrivacyCurtainStatus` packet.
pub const MAX_PRIVACY_CURTAIN_STATUS_BYTES: usize = 512;
/// Default Attended "Knock to Connect" approval timeout in seconds.
pub const KNOCK_APPROVAL_TIMEOUT_SECS: u32 = 30;
/// Maximum JSON bytes permitted in a single `0x34 VideoCodecConfig` packet.
pub const MAX_VIDEO_CODEC_CONFIG_BYTES: usize = 256;
/// Maximum binary Annex-B payload bytes permitted in a single `0x44 VideoFrame` packet.
pub const MAX_VIDEO_FRAME_BYTES: usize = 4 * 1024 * 1024;
/// Maximum JSON bytes permitted in a single `0x45 VideoCodecStatus` packet.
pub const MAX_VIDEO_CODEC_STATUS_BYTES: usize = 512;
/// Maximum JSON bytes permitted in a single `0x35 WindowControlRequest` packet.
pub const MAX_WINDOW_CONTROL_REQUEST_BYTES: usize = 256;
/// Maximum JSON bytes permitted in a single `0x46 WindowControlResponse` packet.
pub const MAX_WINDOW_CONTROL_RESPONSE_BYTES: usize = 16 * 1024;
/// Maximum top-level remote windows returned in a single `0x46 WindowControlResponse`.
pub const MAX_REMOTE_WINDOWS: usize = 32;
/// Maximum absolute relative mouse delta (counts per wire frame) accepted on `0x36`.
pub const RELATIVE_MOUSE_DELTA_MAX: i32 = 32_768;
/// Valid 5-button mask for `0x36 RelativeMouseEvent` (L=0x01, M=0x02, R=0x04, X1=0x08, X2=0x10).
pub const RELATIVE_MOUSE_BUTTON_MASK: u8 = 0x1F;
/// Exact wire payload length (bytes) for `0x36 RelativeMouseEvent`.
pub const RELATIVE_MOUSE_EVENT_PAYLOAD_BYTES: usize = 13;
/// Exact wire payload length (bytes) for `0x37 PenEvent`.
pub const PEN_EVENT_PAYLOAD_BYTES: usize = 20;
/// Exact wire payload length (bytes) for `0x38 PinchGestureEvent`.
pub const PINCH_GESTURE_EVENT_PAYLOAD_BYTES: usize = 18;
/// Maximum stylus pen pressure level (`0..=1024`, matching Win32 `POINTER_PEN_INFO`).
pub const PEN_PRESSURE_MAX: u16 = 1024;
/// Maximum absolute stylus tilt angle in degrees (`-90..=90`).
pub const PEN_TILT_MAX: i8 = 90;
/// Maximum stylus barrel rotation angle in degrees (`0..=359`).
pub const PEN_ROTATION_MAX: u16 = 359;
/// Stylus `pen_flags` bits on `0x37 PenEvent`.
pub const PEN_FLAG_BARREL: u8 = 0x01;
pub const PEN_FLAG_INVERTED: u8 = 0x02;
pub const PEN_FLAG_ERASER: u8 = 0x04;
pub const PEN_FLAGS_MASK: u8 = 0x07;
/// `flags` bit 0 on `0x38 PinchGestureEvent`: prefer native 2-finger `PT_TOUCH` over `Ctrl+Wheel`.
pub const PINCH_FLAG_PREFER_TOUCH: u8 = 0x01;
pub const PINCH_FLAGS_MASK: u8 = 0x01;
/// Maximum absolute pinch scale delta per packet (`±500,000` ppm = `±50%`).
pub const PINCH_SCALE_DELTA_PPM_MAX: i32 = 500_000;
/// Maximum JSON bytes permitted in a single `0x39 AnnotationEvent` packet.
pub const MAX_ANNOTATION_EVENT_BYTES: usize = 4 * 1024;
/// Maximum JSON bytes permitted in a single `0x3A SupportChatMessage` packet.
pub const MAX_SUPPORT_CHAT_MESSAGE_BYTES: usize = 4 * 1024;
/// Maximum JSON bytes permitted in a single `0x47 AnnotationStatus` packet.
pub const MAX_ANNOTATION_STATUS_BYTES: usize = 512;
/// Maximum JSON bytes permitted in a single `0x48 SupportChatEvent` packet.
pub const MAX_SUPPORT_CHAT_EVENT_BYTES: usize = 4 * 1024;
/// Maximum polyline points carried in a single `0x39 AnnotationEvent::StrokeSegment` packet.
pub const MAX_ANNOTATION_POINTS_PER_PACKET: usize = 64;
/// Maximum characters allowed in a single Host ↔ Client support chat message.
pub const MAX_SUPPORT_CHAT_TEXT_CHARS: usize = 1_000;
/// Maximum ephemeral chat messages retained in memory per host / session.
pub const MAX_SUPPORT_CHAT_HISTORY: usize = 100;
/// Default laser / annotation stroke RGB color (`#EF4444` signal red).
pub const DEFAULT_ANNOTATION_COLOR_RGB: u32 = 0x00EF_4444;
/// Default annotation stroke thickness in remote desktop pixels.
pub const DEFAULT_ANNOTATION_THICKNESS_PX: u8 = 4;

fn default_annotation_color_rgb() -> u32 {
    DEFAULT_ANNOTATION_COLOR_RGB
}

fn default_annotation_thickness_px() -> u8 {
    DEFAULT_ANNOTATION_THICKNESS_PX
}

fn sanitize_annotation_color_rgb(raw: u32) -> u32 {
    let rgb = raw & 0x00FF_FFFF;
    if rgb == 0 {
        DEFAULT_ANNOTATION_COLOR_RGB
    } else {
        rgb
    }
}

/// Maximum UTF-8 byte length for a single Host ↔ Client support chat message body (ensures JSON
/// envelope + metadata always fits comfortably under the 4 KiB wire cap even with 4-byte emoji).
pub const MAX_SUPPORT_CHAT_TEXT_BYTES: usize = 3_072;

/// Sanitizes an untrusted support-chat body (strips BiDi overrides and C0/C1 control characters
/// except `\n`, normalizes `\r\n`/`\r` to `\n`, trims outer whitespace, caps at `max_chars` and
/// `MAX_SUPPORT_CHAT_TEXT_BYTES` UTF-8 bytes without splitting codepoints).
pub fn sanitize_support_chat_text(raw: &str, max_chars: usize) -> String {
    let normalized = raw.replace("\r\n", "\n").replace('\r', "\n");
    let cleaned: String = normalized
        .chars()
        .filter(|&c| {
            (c == '\n' || !c.is_control())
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
    let trimmed = cleaned.trim();
    let mut out = String::with_capacity(trimmed.len().min(MAX_SUPPORT_CHAT_TEXT_BYTES));
    for (chars, ch) in trimmed.chars().enumerate() {
        if chars >= max_chars || out.len().saturating_add(ch.len_utf8()) > MAX_SUPPORT_CHAT_TEXT_BYTES
        {
            break;
        }
        out.push(ch);
    }
    out
}

fn sanitize_support_client_msg_id(raw: Option<String>) -> Option<String> {
    let raw = raw?;
    let clean: String = raw
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        .take(64)
        .collect();
    if clean.is_empty() { None } else { Some(clean) }
}

/// Remote desktop pixel coordinate carried inside `0x39 AnnotationEvent::StrokeSegment`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnnotationPoint {
    pub x: i32,
    pub y: i32,
}

impl AnnotationPoint {
    pub fn sanitized(self) -> Self {
        Self {
            x: self.x.clamp(0, MAX_NATIVE_FB_WIDTH as i32),
            y: self.y.clamp(0, MAX_NATIVE_FB_HEIGHT as i32),
        }
    }
}

/// Client-to-host attended support laser pointer / freehand annotation event (`0x39`, max 4 KiB).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AnnotationEventPayload {
    #[serde(rename_all = "camelCase")]
    LaserMove {
        #[serde(default)]
        monitor_index: u32,
        x: i32,
        y: i32,
        #[serde(default = "default_annotation_color_rgb")]
        color_rgb: u32,
    },
    LaserOff,
    #[serde(rename_all = "camelCase")]
    StrokeSegment {
        stroke_id: u64,
        #[serde(default)]
        monitor_index: u32,
        #[serde(default = "default_annotation_color_rgb")]
        color_rgb: u32,
        #[serde(default = "default_annotation_thickness_px")]
        thickness_px: u8,
        #[serde(default)]
        points: Vec<AnnotationPoint>,
        #[serde(default)]
        finished: bool,
    },
    ClearAll,
}

impl AnnotationEventPayload {
    pub fn sanitized(self) -> Self {
        match self {
            Self::LaserMove {
                monitor_index,
                x,
                y,
                color_rgb,
            } => Self::LaserMove {
                monitor_index,
                x: x.clamp(0, MAX_NATIVE_FB_WIDTH as i32),
                y: y.clamp(0, MAX_NATIVE_FB_HEIGHT as i32),
                color_rgb: sanitize_annotation_color_rgb(color_rgb),
            },
            Self::LaserOff => Self::LaserOff,
            Self::StrokeSegment {
                stroke_id,
                monitor_index,
                color_rgb,
                thickness_px,
                points,
                finished,
            } => Self::StrokeSegment {
                stroke_id,
                monitor_index,
                color_rgb: sanitize_annotation_color_rgb(color_rgb),
                thickness_px: thickness_px.clamp(2, 12),
                points: points
                    .into_iter()
                    .take(MAX_ANNOTATION_POINTS_PER_PACKET)
                    .map(AnnotationPoint::sanitized)
                    .collect(),
                finished,
            },
            Self::ClearAll => Self::ClearAll,
        }
    }
}

/// Host-to-client annotation overlay capability & live state (`0x47`, max 512 B JSON).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnnotationStatusPayload {
    pub allowed: bool,
    pub active: bool,
    /// `true` when the host overlay is captured into DXGI video (client skips duplicate local draw);
    /// `false` when `WDA_EXCLUDEFROMCAPTURE` excludes the overlay from capture (client draws 0 ms local vector overlay).
    #[serde(default)]
    pub captured_in_video: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

fn sanitize_status_text_utf8(raw: Option<String>, max_bytes: usize) -> Option<String> {
    let raw = raw?;
    let cleaned: String = raw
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
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut out = String::with_capacity(trimmed.len().min(max_bytes));
    for ch in trimmed.chars() {
        if out.len().saturating_add(ch.len_utf8()) > max_bytes {
            break;
        }
        out.push(ch);
    }
    if out.is_empty() { None } else { Some(out) }
}

impl AnnotationStatusPayload {
    pub fn sanitized(self) -> Self {
        let mut out = Self {
            allowed: self.allowed,
            active: self.active,
            captured_in_video: self.captured_in_video,
            message: sanitize_status_text_utf8(self.message, 160),
            error: sanitize_status_text_utf8(self.error, 160),
        };
        // Guarantee serialized JSON always fits within `MAX_ANNOTATION_STATUS_BYTES` even under
        // worst-case JSON string escaping (e.g. quotes / backslashes).
        let mut limit = 160usize;
        while serde_json::to_vec(&out)
            .map(|v| v.len() > MAX_ANNOTATION_STATUS_BYTES)
            .unwrap_or(true)
            && limit > 0
        {
            limit = limit.saturating_sub(24);
            out.message = sanitize_status_text_utf8(out.message.take(), limit);
            out.error = sanitize_status_text_utf8(out.error.take(), limit);
        }
        out
    }
}

/// Originator of a Host ↔ Client attended support chat message (`0x48`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SupportChatSender {
    Host,
    Client,
    System,
}

/// Client-to-host attended support chat message (`0x3A`, max 4 KiB JSON).
///
/// Note: `sender_name` is strictly advisory and ignored by the host, which always stamps the
/// authenticated `ClientAuth.clientName` into outbound `0x48 SupportChatEvent` broadcasts to
/// prevent sender spoofing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SupportChatMessagePayload {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_msg_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sender_name: Option<String>,
}

impl SupportChatMessagePayload {
    pub fn validated(self) -> Result<Self, String> {
        let text = sanitize_support_chat_text(&self.text, MAX_SUPPORT_CHAT_TEXT_CHARS);
        if text.is_empty() {
            return Err("Support chat message cannot be empty.".into());
        }
        Ok(Self {
            text,
            client_msg_id: sanitize_support_client_msg_id(self.client_msg_id),
            sender_name: sanitize_update_text(self.sender_name, 48),
        })
    }
}

/// Host-to-client attended support chat broadcast event (`0x48`, max 4 KiB JSON).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SupportChatEventPayload {
    pub id: u64,
    pub sender: SupportChatSender,
    pub sender_name: String,
    pub text: String,
    pub timestamp_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_msg_id: Option<String>,
}

impl SupportChatEventPayload {
    pub fn sanitized(self) -> Self {
        let sender_name = sanitize_update_text(Some(self.sender_name), 48).unwrap_or_else(|| {
            match self.sender {
                SupportChatSender::Host => "Host".to_string(),
                SupportChatSender::Client => "Client".to_string(),
                SupportChatSender::System => "System".to_string(),
            }
        });
        Self {
            id: self.id,
            sender: self.sender,
            sender_name,
            text: sanitize_support_chat_text(&self.text, MAX_SUPPORT_CHAT_TEXT_CHARS),
            timestamp_ms: self.timestamp_ms,
            client_msg_id: sanitize_support_client_msg_id(self.client_msg_id),
        }
    }
}

/// Lifecycle phase for a Windows Ink stylus event (`0x37 PenEvent`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum PenPhase {
    HoverEnter = 0,
    HoverMove = 1,
    Down = 2,
    Move = 3,
    Up = 4,
    HoverLeave = 5,
    Cancel = 6,
}

impl PenPhase {
    pub fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::HoverEnter),
            1 => Some(Self::HoverMove),
            2 => Some(Self::Down),
            3 => Some(Self::Move),
            4 => Some(Self::Up),
            5 => Some(Self::HoverLeave),
            6 => Some(Self::Cancel),
            _ => None,
        }
    }

    pub fn is_contact_mutation(self) -> bool {
        matches!(self, Self::Down | Self::Move | Self::Up | Self::Cancel)
    }
}

/// Wire payload (`0x37`, exact 20 bytes) forwarding stylus hover, pressure, tilt, rotation,
/// barrel, and eraser state to a remote Windows host (`InjectSyntheticPointerInput` `PT_PEN`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NativePenEvent {
    pub monitor_index: u32,
    pub x: i32,
    pub y: i32,
    pub phase: PenPhase,
    pub pen_flags: u8,
    pub pressure: u16,
    pub tilt_x: i8,
    pub tilt_y: i8,
    pub rotation: u16,
}

impl NativePenEvent {
    pub fn sanitized(self) -> Self {
        Self {
            monitor_index: self.monitor_index,
            x: self.x.clamp(0, MAX_NATIVE_FB_WIDTH as i32),
            y: self.y.clamp(0, MAX_NATIVE_FB_HEIGHT as i32),
            phase: self.phase,
            pen_flags: self.pen_flags & PEN_FLAGS_MASK,
            pressure: self.pressure.min(PEN_PRESSURE_MAX),
            tilt_x: self.tilt_x.clamp(-PEN_TILT_MAX, PEN_TILT_MAX),
            tilt_y: self.tilt_y.clamp(-PEN_TILT_MAX, PEN_TILT_MAX),
            rotation: self.rotation.min(PEN_ROTATION_MAX),
        }
    }
}

/// Lifecycle phase for a trackpad pinch-to-zoom gesture (`0x38 PinchGestureEvent`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum PinchPhase {
    Start = 0,
    Update = 1,
    End = 2,
    Cancel = 3,
}

impl PinchPhase {
    pub fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::Start),
            1 => Some(Self::Update),
            2 => Some(Self::End),
            3 => Some(Self::Cancel),
            _ => None,
        }
    }
}

/// Wire payload (`0x38`, exact 18 bytes) forwarding Direct Manipulation pinch-to-zoom gestures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NativePinchGestureEvent {
    pub monitor_index: u32,
    pub x: i32,
    pub y: i32,
    pub phase: PinchPhase,
    pub flags: u8,
    /// Relative scale change in parts-per-million (`+100_000` = `+10%` zoom in, clamped `±500_000`).
    pub scale_delta_ppm: i32,
}

impl NativePinchGestureEvent {
    pub fn sanitized(self) -> Self {
        let clamped_scale = if self.phase == PinchPhase::Update {
            self.scale_delta_ppm
                .clamp(-PINCH_SCALE_DELTA_PPM_MAX, PINCH_SCALE_DELTA_PPM_MAX)
        } else {
            0
        };
        Self {
            monitor_index: self.monitor_index,
            x: self.x.clamp(0, MAX_NATIVE_FB_WIDTH as i32),
            y: self.y.clamp(0, MAX_NATIVE_FB_HEIGHT as i32),
            phase: self.phase,
            flags: self.flags & PINCH_FLAGS_MASK,
            scale_delta_ppm: clamped_scale,
        }
    }

    pub fn prefer_touch_pinch(self) -> bool {
        (self.flags & PINCH_FLAG_PREFER_TOUCH) != 0
    }
}

/// Saturating scale-delta coalescer for consecutive `PinchPhase::Update` frames.
pub fn coalesce_pinch_scale_ppm(a: i32, b: i32) -> i32 {
    a.saturating_add(b)
        .clamp(-PINCH_SCALE_DELTA_PPM_MAX, PINCH_SCALE_DELTA_PPM_MAX)
}

/// Drift-free fractional scroll accumulator converting notched mouse wheels (`lines`) and
/// Direct Manipulation precision touchpad pans (`pixels`) into Win32 `MOUSEEVENTF_WHEEL` /
/// `MOUSEEVENTF_HWHEEL` deltas.
///
/// Sign contract (aligned with GPUI 0.3 `gpui_platform_windows`):
/// - Input `+dy` = scroll up (content down) -> output `+wheel_y` (`MOUSEEVENTF_WHEEL` up).
/// - Input `+dx` = scroll left (content right; GPUI negates `WM_MOUSEHWHEEL` & Direct Manipulation)
///   -> output `-wheel_x` (`MOUSEEVENTF_HWHEEL` left; negative `dx` produces `+wheel_x` right).
#[derive(Debug, Clone, Default)]
pub struct PrecisionScrollAccumulator {
    rem_x: f32,
    rem_y: f32,
}

impl PrecisionScrollAccumulator {
    /// `120` wheel units per standard 3-line Windows detent = `40.0` wheel units per line.
    pub const WHEEL_UNITS_PER_LINE: f32 = 40.0;
    /// `60` logical pixels of smooth trackpad pan ≈ `120` Win32 wheel units (`2.0` units/px).
    pub const WHEEL_UNITS_PER_PIXEL: f32 = 2.0;
    /// Maximum single-event Win32 wheel delta (`10` standard detents).
    pub const MAX_WHEEL_DELTA: i32 = 1_200;

    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&mut self) {
        self.rem_x = 0.0;
        self.rem_y = 0.0;
    }

    /// Accumulates a `ScrollDelta::Lines(dx, dy)` event and returns `(wheel_y, wheel_x)`.
    pub fn accumulate_lines(&mut self, lines_x: f32, lines_y: f32) -> (i16, i16) {
        let lx = if lines_x.is_finite() { lines_x } else { 0.0 };
        let ly = if lines_y.is_finite() { lines_y } else { 0.0 };
        self.accumulate_scaled(-lx * Self::WHEEL_UNITS_PER_LINE, ly * Self::WHEEL_UNITS_PER_LINE)
    }

    /// Accumulates a `ScrollDelta::Pixels(dx, dy)` precision trackpad event and returns `(wheel_y, wheel_x)`.
    pub fn accumulate_pixels(&mut self, px_x: f32, px_y: f32) -> (i16, i16) {
        let px_x = if px_x.is_finite() { px_x } else { 0.0 };
        let px_y = if px_y.is_finite() { px_y } else { 0.0 };
        self.accumulate_scaled(
            -px_x * Self::WHEEL_UNITS_PER_PIXEL,
            px_y * Self::WHEEL_UNITS_PER_PIXEL,
        )
    }

    fn accumulate_scaled(&mut self, units_x: f32, units_y: f32) -> (i16, i16) {
        let total_x = (if self.rem_x.is_finite() { self.rem_x } else { 0.0 }) + units_x;
        let total_y = (if self.rem_y.is_finite() { self.rem_y } else { 0.0 }) + units_y;
        let emit_x = total_x.trunc();
        let emit_y = total_y.trunc();
        let next_rx = total_x - emit_x;
        let next_ry = total_y - emit_y;
        self.rem_x = if next_rx.is_finite() { next_rx } else { 0.0 };
        self.rem_y = if next_ry.is_finite() { next_ry } else { 0.0 };
        let wy = (emit_y as i32).clamp(-Self::MAX_WHEEL_DELTA, Self::MAX_WHEEL_DELTA) as i16;
        let wx = (emit_x as i32).clamp(-Self::MAX_WHEEL_DELTA, Self::MAX_WHEEL_DELTA) as i16;
        (wy, wx)
    }
}

/// Drift-free fractional accumulator converting `scale_delta_ppm` (`+100_000` = `+10%`) into smooth
/// high-resolution `Ctrl + Wheel` deltas (`10%` zoom ≈ `120` wheel units).
#[derive(Debug, Clone, Default)]
pub struct PinchWheelAccumulator {
    rem: f32,
}

impl PinchWheelAccumulator {
    /// `+100,000` ppm (`+10%` pinch) = `+120` wheel units -> `0.0012` wheel units / ppm.
    pub const WHEEL_UNITS_PER_PPM: f32 = 120.0 / 100_000.0;
    pub const MAX_WHEEL_DELTA: i32 = 600;

    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&mut self) {
        self.rem = 0.0;
    }

    pub fn accumulate_ppm(&mut self, scale_delta_ppm: i32) -> i16 {
        let clamped = scale_delta_ppm.clamp(-PINCH_SCALE_DELTA_PPM_MAX, PINCH_SCALE_DELTA_PPM_MAX);
        let total = (if self.rem.is_finite() { self.rem } else { 0.0 })
            + (clamped as f32) * Self::WHEEL_UNITS_PER_PPM;
        let emit = total.trunc();
        let next_rem = total - emit;
        self.rem = if next_rem.is_finite() { next_rem } else { 0.0 };
        (emit as i32).clamp(-Self::MAX_WHEEL_DELTA, Self::MAX_WHEEL_DELTA) as i16
    }
}

/// Saturating delta coalescer for consecutive pure-motion `0x36 RelativeMouseEvent` frames.
pub fn coalesce_relative_mouse_deltas(dx_a: i32, dy_a: i32, dx_b: i32, dy_b: i32) -> (i32, i32) {
    (
        dx_a.saturating_add(dx_b)
            .clamp(-RELATIVE_MOUSE_DELTA_MAX, RELATIVE_MOUSE_DELTA_MAX),
        dy_a.saturating_add(dy_b)
            .clamp(-RELATIVE_MOUSE_DELTA_MAX, RELATIVE_MOUSE_DELTA_MAX),
    )
}
/// Minimum Adaptive Bitrate target in kbps (1.5 Mbps desktop default).
pub const VIDEO_MIN_BITRATE_KBPS: u32 = 1_500;
/// Minimum Adaptive Bitrate target in kbps for cellular/low-bandwidth mobile streams (300 kbps).
pub const VIDEO_CELLULAR_MIN_BITRATE_KBPS: u32 = 300;
/// Default Auto bitrate ceiling in kbps (15 Mbps desktop default).
pub const VIDEO_DEFAULT_AUTO_MAX_BITRATE_KBPS: u32 = 15_000;
/// Default Auto bitrate ceiling in kbps when `low_bandwidth_profile` is active (4 Mbps).
pub const VIDEO_CELLULAR_DEFAULT_MAX_BITRATE_KBPS: u32 = 4_000;
/// Maximum user-configurable bitrate ceiling in kbps (50 Mbps).
pub const VIDEO_MAX_BITRATE_KBPS: u32 = 50_000;
/// Bounds for client-requested explicit FPS cap (`0` = host default).
pub const VIDEO_MIN_FPS_CAP: u32 = 10;
pub const VIDEO_MAX_FPS_CAP: u32 = 120;
/// Bounds for client-requested keyframe/GOP cadence in seconds (`0` = profile default).
pub const VIDEO_MIN_KEYFRAME_INTERVAL_SECS: u32 = 2;
/// Default desktop GOP interval (8 s) over reliable TLS/QUIC Media streams; explicit client
/// `RequestKeyframe` handles instant recovery on reconnect, decode error, or monitor switch
/// without periodic 2 s IDR bitrate spikes.
pub const VIDEO_DEFAULT_KEYFRAME_INTERVAL_SECS: u32 = 8;
pub const VIDEO_MAX_KEYFRAME_INTERVAL_SECS: u32 = 10;
/// Maximum simultaneous touch contacts carried in a single `0x3F TouchEvent` frame.
pub const MAX_TOUCH_CONTACTS_PER_EVENT: usize = 10;
/// Fixed header length (bytes) for `0x3F TouchEvent` (`monitor_index: u32 + contact_count: u8`).
pub const TOUCH_EVENT_HEADER_BYTES: usize = 5;
/// Fixed wire size (bytes) per touch contact inside `0x3F TouchEvent`.
pub const TOUCH_CONTACT_WIRE_BYTES: usize = 20;
/// Maximum wire payload length (bytes) for `0x3F TouchEvent` (`5 + 10 * 20 = 205 B`).
pub const MAX_TOUCH_EVENT_PAYLOAD_BYTES: usize =
    TOUCH_EVENT_HEADER_BYTES + MAX_TOUCH_CONTACTS_PER_EVENT * TOUCH_CONTACT_WIRE_BYTES;
/// Maximum touch contact bounding-box width/height in remote desktop pixels.
pub const TOUCH_CONTACT_MAX_DIM: u16 = 512;
/// Maximum touch contact pressure level (`0..=1024`, matching Win32 `POINTER_TOUCH_INFO`).
pub const TOUCH_PRESSURE_MAX: u16 = 1024;
/// Touch contact flags bitmask on `0x3F TouchEvent`.
pub const TOUCH_FLAG_PRIMARY: u8 = 0x01;
pub const TOUCH_FLAG_CONFIDENCE: u8 = 0x02;
pub const TOUCH_FLAGS_MASK: u8 = 0x03;
/// Exact wire payload length (bytes) for `0x3E GamepadEvent`.
pub const GAMEPAD_EVENT_PAYLOAD_BYTES: usize = 17;
/// Maximum simultaneous virtual XInput controller slots (`0..=3`).
pub const MAX_GAMEPAD_SLOTS: u8 = 4;
/// `flags` bit 0 on `0x3E GamepadEvent`: `1` = plugged in / active, `0` = unplug slot.
pub const GAMEPAD_FLAG_CONNECTED: u8 = 0x01;
pub const GAMEPAD_FLAGS_MASK: u8 = 0x01;
/// Valid Xbox 360 / XUSB 16-bit button bitmask (bit 11 reserved).
pub const GAMEPAD_BUTTONS_VALID_MASK: u16 = 0xF7FF;
/// Maximum JSON bytes permitted in a single `0x4C GamepadStatus` packet.
pub const MAX_GAMEPAD_STATUS_BYTES: usize = 512;
/// Maximum discrete supported display modes returned in one `0x42 DisplayModeResponse`.
pub const MAX_DISPLAY_MODES_PER_RESPONSE: usize = 32;
/// Minimum safe resolution width/height allowed for dynamic display resizing.
pub const DISPLAY_MODE_MIN_WIDTH: u32 = 800;
pub const DISPLAY_MODE_MIN_HEIGHT: u32 = 600;
/// Maximum safe resolution width/height allowed for dynamic display resizing.
pub const DISPLAY_MODE_MAX_WIDTH: u32 = 7680;
pub const DISPLAY_MODE_MAX_HEIGHT: u32 = 4320;
/// Default rollback confirmation timeout (seconds) after applying a new remote display mode.
pub const DISPLAY_MODE_CONFIRM_TIMEOUT_SECS: u32 = 15;
/// Supported Windows DPI scaling percentages for dynamic display scaling.
pub const SUPPORTED_DPI_SCALE_PRESETS: [u32; 5] = [100, 125, 150, 175, 200];
/// Protocol-level cap on any single `0x15 AudioFrame` payload (leaves headroom for future codecs;
/// Opus packets are further capped at `audio::MAX_AUDIO_OPUS_PACKET_BYTES` = 4,000 bytes).
pub const MAX_NATIVE_AUDIO_PACKET_BYTES: usize = 16 * 1024;
/// Maximum width or height (pixels) of a single `0x1C CursorShapeUpdate` RGBA bitmap.
pub const MAX_NATIVE_CURSOR_DIM: u16 = 128;
/// Maximum decoded RGBA8888 byte length for a cursor shape bitmap (`128 × 128 × 4 = 64 KiB`).
pub const MAX_NATIVE_CURSOR_RGBA_BYTES: usize =
    (MAX_NATIVE_CURSOR_DIM as usize) * (MAX_NATIVE_CURSOR_DIM as usize) * 4;
/// Maximum wire payload bytes permitted in a single `0x1C CursorShapeUpdate` packet.
pub const MAX_NATIVE_CURSOR_PACKET_BYTES: usize = 128 * 1024;
/// DXGI pointer shape type constants (`DXGI_OUTDUPL_POINTER_SHAPE_TYPE`) usable on all platforms.
pub const DXGI_POINTER_SHAPE_MONOCHROME: u32 = 1;
pub const DXGI_POINTER_SHAPE_COLOR: u32 = 2;
pub const DXGI_POINTER_SHAPE_MASKED_COLOR: u32 = 4;
pub const MAX_NATIVE_FB_WIDTH: u32 = 7680;
pub const MAX_NATIVE_FB_HEIGHT: u32 = 4320;
pub const MAX_NATIVE_MOVES_PER_FRAME: usize = 256;
pub const MAX_NATIVE_TILES_PER_FRAME: usize = 1024;
pub const MAX_NATIVE_DECODED_BYTES_PER_FRAME: usize = 128 * 1024 * 1024;
/// Tiles up to 65,536 pixels (e.g. 256×256) use lossless LZ4 for razor-sharp text;
/// larger motion regions use fast JPEG for silky 60fps scrolling/video over LAN & Tailscale.
pub const LZ4_TILE_PIXEL_THRESHOLD: usize = 65_536;

type HmacSha256 = Hmac<Sha256>;

// Message type tags on the framed TLS wire
const TAG_SERVER_HELLO: u8 = 0x01;
const TAG_CLIENT_AUTH: u8 = 0x02;
const TAG_AUTH_RESULT: u8 = 0x03;
const TAG_FRAME_UPDATE: u8 = 0x10;
const TAG_MONITORS_CHANGED: u8 = 0x11;
const TAG_CLIPBOARD_UPDATE: u8 = 0x12;
const TAG_FILE_TRANSFER_ACK: u8 = 0x13;
const TAG_PONG: u8 = 0x14;
const TAG_AUDIO_FRAME: u8 = 0x15;
const TAG_AUDIO_STATUS: u8 = 0x16;
const TAG_CLIPBOARD_IMAGE_UPDATE: u8 = 0x17;
const TAG_HOST_TELEMETRY: u8 = 0x18;
const TAG_DISCONNECT_NOTICE: u8 = 0x19;
const TAG_UI_TREE_RESPONSE: u8 = 0x1A;
const TAG_HOST_UPDATE_STATUS: u8 = 0x1B;
const TAG_CURSOR_SHAPE_UPDATE: u8 = 0x1C;
const TAG_FILE_LIST_RESPONSE: u8 = 0x1D;
const TAG_FILE_CHUNK_DATA: u8 = 0x1E;
const TAG_FILE_TRANSFER_EVENT: u8 = 0x1F;
const TAG_MOUSE_EVENT: u8 = 0x20;
const TAG_KEY_EVENT: u8 = 0x21;
const TAG_CLIPBOARD_SET: u8 = 0x22;
const TAG_SELECT_MONITOR: u8 = 0x23;
const TAG_REQUEST_KEYFRAME: u8 = 0x24;
const TAG_FILE_UPLOAD: u8 = 0x25;
const TAG_PING: u8 = 0x26;
const TAG_SET_AUDIO: u8 = 0x27;
const TAG_CLIPBOARD_IMAGE_SET: u8 = 0x28;
const TAG_UI_TREE_REQUEST: u8 = 0x29;
const TAG_HOST_UPDATE_REQUEST: u8 = 0x2A;
const TAG_SUBSCRIBE_MONITORS: u8 = 0x2B;
const TAG_MONITOR_MOUSE_EVENT: u8 = 0x2C;
const TAG_FILE_LIST_REQUEST: u8 = 0x2D;
const TAG_FILE_TRANSFER_BEGIN: u8 = 0x2E;
const TAG_FILE_CHUNK_UPLOAD: u8 = 0x2F;
const TAG_FILE_TRANSFER_CANCEL: u8 = 0x30;
const TAG_POWER_ACTION_REQUEST: u8 = 0x31;
const TAG_DISPLAY_MODE_REQUEST: u8 = 0x32;
const TAG_PRIVACY_CURTAIN_REQUEST: u8 = 0x33;
const TAG_VIDEO_CODEC_CONFIG: u8 = 0x34;
const TAG_WINDOW_CONTROL_REQUEST: u8 = 0x35;
const TAG_RELATIVE_MOUSE_EVENT: u8 = 0x36;
const TAG_PEN_EVENT: u8 = 0x37;
const TAG_PINCH_GESTURE_EVENT: u8 = 0x38;
const TAG_ANNOTATION_EVENT: u8 = 0x39;
const TAG_SUPPORT_CHAT_MESSAGE: u8 = 0x3A;
const TAG_SHELL_CONTROL: u8 = 0x3B;
const TAG_SHELL_INPUT: u8 = 0x3C;
const TAG_FILE_BROWSER_REQUEST: u8 = 0x3D;
const TAG_GAMEPAD_EVENT: u8 = 0x3E;
const TAG_TOUCH_EVENT: u8 = 0x3F;
// Placed at 0x40..=0x5F (skipping 0x20..=0x3F client->host range) so host->client tags never collide.
const TAG_POWER_ACTION_RESULT: u8 = 0x40;
const TAG_AUTH_PENDING: u8 = 0x41;
const TAG_DISPLAY_MODE_RESPONSE: u8 = 0x42;
const TAG_PRIVACY_CURTAIN_STATUS: u8 = 0x43;
const TAG_VIDEO_FRAME: u8 = 0x44;
const TAG_VIDEO_CODEC_STATUS: u8 = 0x45;
const TAG_WINDOW_CONTROL_RESPONSE: u8 = 0x46;
const TAG_ANNOTATION_STATUS: u8 = 0x47;
const TAG_SUPPORT_CHAT_EVENT: u8 = 0x48;
const TAG_SHELL_OUTPUT: u8 = 0x49;
const TAG_SHELL_EVENT: u8 = 0x4A;
const TAG_FILE_BROWSER_RESPONSE: u8 = 0x4B;
const TAG_GAMEPAD_STATUS: u8 = 0x4C;

/// Lifecycle phase for a native multi-touch contact (`0x3F TouchEvent`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[repr(u8)]
pub enum TouchPhase {
    Down = 0,
    Move = 1,
    Up = 2,
    Cancel = 3,
}

impl TouchPhase {
    pub fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::Down),
            1 => Some(Self::Move),
            2 => Some(Self::Up),
            3 => Some(Self::Cancel),
            _ => None,
        }
    }
}

/// Single finger contact carried inside `0x3F TouchEvent` (exact 20 bytes on wire).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TouchContact {
    pub contact_id: u32,
    pub phase: TouchPhase,
    pub flags: u8,
    pub x: i32,
    pub y: i32,
    pub contact_width: u16,
    pub contact_height: u16,
    pub pressure: u16,
}

impl TouchContact {
    pub fn sanitized(self) -> Self {
        Self {
            contact_id: self.contact_id,
            phase: self.phase,
            flags: self.flags & TOUCH_FLAGS_MASK,
            x: self.x.clamp(0, MAX_NATIVE_FB_WIDTH as i32),
            y: self.y.clamp(0, MAX_NATIVE_FB_HEIGHT as i32),
            contact_width: self.contact_width.min(TOUCH_CONTACT_MAX_DIM),
            contact_height: self.contact_height.min(TOUCH_CONTACT_MAX_DIM),
            pressure: self.pressure.min(TOUCH_PRESSURE_MAX),
        }
    }

    pub fn is_primary(self) -> bool {
        (self.flags & TOUCH_FLAG_PRIMARY) != 0
    }

    pub fn has_confidence(self) -> bool {
        (self.flags & TOUCH_FLAG_CONFIDENCE) != 0
    }
}

/// Client-to-host native multi-touch frame (`0x3F`, strictly human-only, `1..=10` contacts).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TouchEventPayload {
    pub monitor_index: u32,
    pub contacts: Vec<TouchContact>,
}

impl TouchEventPayload {
    /// Enforces `1..=10` contacts, unique `contact_id` per frame, and clamped coordinates/pressure.
    pub fn validated(self) -> Result<Self, String> {
        if self.contacts.is_empty() || self.contacts.len() > MAX_TOUCH_CONTACTS_PER_EVENT {
            return Err(format!(
                "TouchEvent contact count {} out of bounds (1..={MAX_TOUCH_CONTACTS_PER_EVENT}).",
                self.contacts.len()
            ));
        }
        let mut clean = Vec::with_capacity(self.contacts.len());
        for c in self.contacts {
            if clean
                .iter()
                .any(|prev: &TouchContact| prev.contact_id == c.contact_id)
            {
                return Err(format!(
                    "TouchEvent contains duplicate contact_id {} in the same frame.",
                    c.contact_id
                ));
            }
            clean.push(c.sanitized());
        }
        Ok(Self {
            monitor_index: self.monitor_index,
            contacts: clean,
        })
    }
}

/// Client-to-host virtual Xbox 360 / XInput gamepad report (`0x3E`, exact 17 B BE, opt-in Owner-only).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GamepadEventPayload {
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

impl GamepadEventPayload {
    pub fn validated(self) -> Result<Self, String> {
        if self.slot >= MAX_GAMEPAD_SLOTS {
            return Err(format!(
                "GamepadEvent slot {} out of bounds (0..={}).",
                self.slot,
                MAX_GAMEPAD_SLOTS - 1
            ));
        }
        if !self.connected {
            return Ok(Self {
                slot: self.slot,
                connected: false,
                buttons: 0,
                left_trigger: 0,
                right_trigger: 0,
                thumb_lx: 0,
                thumb_ly: 0,
                thumb_rx: 0,
                thumb_ry: 0,
                seq: self.seq,
            });
        }
        Ok(Self {
            slot: self.slot,
            connected: true,
            buttons: self.buttons & GAMEPAD_BUTTONS_VALID_MASK,
            left_trigger: self.left_trigger,
            right_trigger: self.right_trigger,
            thumb_lx: self.thumb_lx,
            thumb_ly: self.thumb_ly,
            thumb_rx: self.thumb_rx,
            thumb_ry: self.thumb_ry,
            seq: self.seq,
        })
    }
}

/// Host ViGEmBus kernel driver runtime availability reported over `0x4C GamepadStatus`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GamepadDriverState {
    #[default]
    NotInstalled,
    Ready,
    Error,
}

/// Event category carried by `0x4C GamepadStatus`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GamepadStatusKind {
    #[default]
    Policy,
    SlotState,
    Rumble,
    Error,
}

/// Structured machine-readable error codes for `0x4C GamepadStatus`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GamepadErrorCode {
    PolicyDisabled,
    DriverMissing,
    SlotBusy,
    IoError,
}

/// Host-to-client virtual gamepad policy, slot state, rumble haptic feedback, or error (`0x4C`, <= 512 B JSON).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GamepadStatusPayload {
    #[serde(default)]
    pub kind: GamepadStatusKind,
    #[serde(default)]
    pub allowed: bool,
    #[serde(default)]
    pub driver_state: GamepadDriverState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slot: Option<u8>,
    #[serde(default)]
    pub connected: bool,
    #[serde(default)]
    pub active_slots_mask: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub led_number: Option<u8>,
    #[serde(default)]
    pub large_motor: u8,
    #[serde(default)]
    pub small_motor: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<GamepadErrorCode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

impl GamepadStatusPayload {
    pub fn sanitized(self) -> Self {
        let mut out = Self {
            kind: self.kind,
            allowed: self.allowed,
            driver_state: self.driver_state,
            slot: self.slot.filter(|&s| s < MAX_GAMEPAD_SLOTS),
            connected: self.connected,
            active_slots_mask: self.active_slots_mask & 0x0F,
            led_number: self.led_number.filter(|&n| n < MAX_GAMEPAD_SLOTS),
            large_motor: self.large_motor,
            small_motor: self.small_motor,
            code: self.code,
            message: sanitize_status_text_utf8(self.message, 180),
        };
        while serde_json::to_vec(&out)
            .map(|v| v.len())
            .unwrap_or(usize::MAX)
            > MAX_GAMEPAD_STATUS_BYTES
        {
            if let Some(ref mut msg) = out.message {
                if msg.pop().is_some() {
                    if msg.is_empty() {
                        out.message = None;
                    }
                    continue;
                }
                out.message = None;
            } else {
                break;
            }
        }
        out
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum TileEncoding {
    Lz4Rgba = 1,
    Jpeg = 2,
    RawRgba = 3,
}

impl TileEncoding {
    pub fn from_u8(v: u8) -> Option<Self> {
        match v {
            1 => Some(Self::Lz4Rgba),
            2 => Some(Self::Jpeg),
            3 => Some(Self::RawRgba),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum AudioCodec {
    Opus = 1,
}

impl AudioCodec {
    pub fn from_u8(v: u8) -> Option<Self> {
        match v {
            1 => Some(Self::Opus),
            _ => None,
        }
    }
}

/// Well-known Windows system cursor shapes classified on the host for zero-bitmap fast-path sync.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum StandardCursorKind {
    Custom = 0,
    Arrow = 1,
    IBeam = 2,
    PointingHand = 3,
    Crosshair = 4,
    ResizeWe = 5,
    ResizeNs = 6,
    ResizeNwse = 7,
    ResizeNesw = 8,
    ResizeAll = 9,
    NotAllowed = 10,
    Wait = 11,
    AppStarting = 12,
    Help = 13,
    UpArrow = 14,
    Hidden = 15,
}

impl StandardCursorKind {
    pub fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::Custom),
            1 => Some(Self::Arrow),
            2 => Some(Self::IBeam),
            3 => Some(Self::PointingHand),
            4 => Some(Self::Crosshair),
            5 => Some(Self::ResizeWe),
            6 => Some(Self::ResizeNs),
            7 => Some(Self::ResizeNwse),
            8 => Some(Self::ResizeNesw),
            9 => Some(Self::ResizeAll),
            10 => Some(Self::NotAllowed),
            11 => Some(Self::Wait),
            12 => Some(Self::AppStarting),
            13 => Some(Self::Help),
            14 => Some(Self::UpArrow),
            15 => Some(Self::Hidden),
            _ => None,
        }
    }

    /// True for the 7 standard cursors that GPUI natively maps to Windows OS hardware cursors
    /// (`IDC_ARROW`, `IDC_IBEAM`, `IDC_HAND`, `IDC_CROSS`, `IDC_SIZEWE`, `IDC_SIZENS`, `IDC_NO`).
    /// When the host classifies one of these, it skips transmitting any pixel bitmap (~19 B wire packet).
    pub fn has_native_os_mapping(self) -> bool {
        matches!(
            self,
            Self::Arrow
                | Self::IBeam
                | Self::PointingHand
                | Self::Crosshair
                | Self::ResizeWe
                | Self::ResizeNs
                | Self::NotAllowed
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum CursorBitmapEncoding {
    None = 0,
    Lz4Rgba = 1,
}

impl CursorBitmapEncoding {
    pub fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::None),
            1 => Some(Self::Lz4Rgba),
            _ => None,
        }
    }
}

/// Wire payload (`0x1C`) carrying a remote cursor visibility/shape update from host to client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeCursorShapeUpdate {
    pub shape_id: u64,
    pub visible: bool,
    pub standard: StandardCursorKind,
    pub width: u16,
    pub height: u16,
    pub hotspot_x: u16,
    pub hotspot_y: u16,
    pub encoding: CursorBitmapEncoding,
    pub payload: Vec<u8>,
}

/// Decoded, validated remote cursor state ready for GPUI viewport rendering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteCursorShape {
    pub shape_id: u64,
    pub visible: bool,
    pub standard: StandardCursorKind,
    pub width: u16,
    pub height: u16,
    pub hotspot_x: u16,
    pub hotspot_y: u16,
    /// Decoded RGBA8888 pixels (`width * height * 4`), or `None` for hidden / native OS cursors.
    pub rgba: Option<Arc<Vec<u8>>>,
}

/// Computes a deterministic 64-bit deduplication hash for a cursor shape state.
pub fn compute_cursor_shape_hash(
    visible: bool,
    standard: StandardCursorKind,
    width: u16,
    height: u16,
    hotspot_x: u16,
    hotspot_y: u16,
    rgba: Option<&[u8]>,
) -> u64 {
    let mut hasher = Sha256::new();
    hasher.update(b"VDXP-CURSOR-V1");
    hasher.update([u8::from(visible), standard as u8]);
    hasher.update(width.to_be_bytes());
    hasher.update(height.to_be_bytes());
    hasher.update(hotspot_x.to_be_bytes());
    hasher.update(hotspot_y.to_be_bytes());
    if let Some(pixels) = rgba {
        hasher.update((pixels.len() as u32).to_be_bytes());
        hasher.update(pixels);
    }
    let digest = hasher.finalize();
    u64::from_be_bytes(digest[0..8].try_into().unwrap())
}

/// Builds a compact zero-bitmap `0x1C` update for a hidden or native-OS-mapped standard cursor.
pub fn build_standard_cursor_update(
    visible: bool,
    standard: StandardCursorKind,
) -> NativeCursorShapeUpdate {
    let effective_std = if visible {
        standard
    } else {
        StandardCursorKind::Hidden
    };
    let shape_id = compute_cursor_shape_hash(visible, effective_std, 0, 0, 0, 0, None);
    NativeCursorShapeUpdate {
        shape_id,
        visible,
        standard: effective_std,
        width: 0,
        height: 0,
        hotspot_x: 0,
        hotspot_y: 0,
        encoding: CursorBitmapEncoding::None,
        payload: Vec::new(),
    }
}

/// Validates and LZ4-compresses an RGBA8888 cursor bitmap (`<= 128×128`) into a `0x1C` wire packet.
pub fn encode_cursor_shape_rgba(
    standard: StandardCursorKind,
    width: u16,
    height: u16,
    hotspot_x: u16,
    hotspot_y: u16,
    rgba: &[u8],
) -> Result<NativeCursorShapeUpdate, String> {
    if width == 0 || height == 0 || width > MAX_NATIVE_CURSOR_DIM || height > MAX_NATIVE_CURSOR_DIM {
        return Err(format!(
            "Cursor dimensions {width}x{height} out of valid bounds (1..={MAX_NATIVE_CURSOR_DIM})"
        ));
    }
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|p| p.checked_mul(4))
        .ok_or_else(|| "Cursor bitmap size overflow".to_string())?;
    if rgba.len() != expected || expected > MAX_NATIVE_CURSOR_RGBA_BYTES {
        return Err(format!(
            "Cursor RGBA length {} does not match expected {expected}",
            rgba.len()
        ));
    }
    let hx = hotspot_x.min(width.saturating_sub(1));
    let hy = hotspot_y.min(height.saturating_sub(1));
    let compressed = lz4_flex::compress_prepend_size(rgba);
    if compressed.len() > MAX_NATIVE_CURSOR_PACKET_BYTES.saturating_sub(19) {
        return Err(format!(
            "Compressed cursor payload ({} bytes) exceeds limit",
            compressed.len()
        ));
    }
    let shape_id = compute_cursor_shape_hash(true, standard, width, height, hx, hy, Some(rgba));
    Ok(NativeCursorShapeUpdate {
        shape_id,
        visible: true,
        standard,
        width,
        height,
        hotspot_x: hx,
        hotspot_y: hy,
        encoding: CursorBitmapEncoding::Lz4Rgba,
        payload: compressed,
    })
}

/// Validates and decodes a `0x1C CursorShapeUpdate` into a client-ready `RemoteCursorShape`.
/// Enforces exact decompressed size matching BEFORE allocating to block LZ4 zip-bomb DoS.
pub fn decode_cursor_shape_update(
    update: &NativeCursorShapeUpdate,
) -> Result<RemoteCursorShape, String> {
    if !update.visible {
        if update.encoding != CursorBitmapEncoding::None || !update.payload.is_empty() {
            return Err("Hidden cursor update must not carry bitmap payload".into());
        }
        return Ok(RemoteCursorShape {
            shape_id: update.shape_id,
            visible: false,
            standard: StandardCursorKind::Hidden,
            width: 0,
            height: 0,
            hotspot_x: 0,
            hotspot_y: 0,
            rgba: None,
        });
    }
    match update.encoding {
        CursorBitmapEncoding::None => {
            if !update.payload.is_empty() {
                return Err("Cursor update with encoding=None must have empty payload".into());
            }
            Ok(RemoteCursorShape {
                shape_id: update.shape_id,
                visible: true,
                standard: update.standard,
                width: 0,
                height: 0,
                hotspot_x: 0,
                hotspot_y: 0,
                rgba: None,
            })
        }
        CursorBitmapEncoding::Lz4Rgba => {
            if update.width == 0
                || update.height == 0
                || update.width > MAX_NATIVE_CURSOR_DIM
                || update.height > MAX_NATIVE_CURSOR_DIM
            {
                return Err(format!(
                    "Invalid cursor bitmap dimensions {}x{}",
                    update.width, update.height
                ));
            }
            if update.hotspot_x >= update.width || update.hotspot_y >= update.height {
                return Err(format!(
                    "Cursor hotspot ({},{}) outside {}x{}",
                    update.hotspot_x, update.hotspot_y, update.width, update.height
                ));
            }
            let expected = (update.width as usize)
                .checked_mul(update.height as usize)
                .and_then(|p| p.checked_mul(4))
                .ok_or_else(|| "Cursor bitmap size overflow".to_string())?;
            if expected > MAX_NATIVE_CURSOR_RGBA_BYTES {
                return Err("Cursor bitmap exceeds max decoded cap".into());
            }
            if update.payload.len() < 4
                || update.payload.len() > MAX_NATIVE_CURSOR_PACKET_BYTES.saturating_sub(19)
            {
                return Err(format!(
                    "Invalid cursor LZ4 payload length: {}",
                    update.payload.len()
                ));
            }
            let declared = u32::from_le_bytes(update.payload[0..4].try_into().unwrap()) as usize;
            if declared != expected {
                return Err(format!(
                    "Cursor LZ4 declared size {declared} != expected {expected}"
                ));
            }
            let mut rgba = vec![0u8; expected];
            let written = lz4_flex::block::decompress_into(&update.payload[4..], &mut rgba)
                .map_err(|e| format!("Cursor LZ4 decode failed: {e}"))?;
            if written != expected {
                return Err(format!(
                    "Cursor LZ4 wrote {written} bytes != expected {expected}"
                ));
            }
            Ok(RemoteCursorShape {
                shape_id: update.shape_id,
                visible: true,
                standard: update.standard,
                width: update.width,
                height: update.height,
                hotspot_x: update.hotspot_x,
                hotspot_y: update.hotspot_y,
                rgba: Some(Arc::new(rgba)),
            })
        }
    }
}

/// Downscales an RGBA8888 cursor bitmap proportionally if either axis exceeds `MAX_NATIVE_CURSOR_DIM`
/// (`128px`), scaling the hotspot proportionally and clamping strictly within `(0..w, 0..h)`.
pub fn clamp_cursor_rgba_dimensions(
    width: u32,
    height: u32,
    hotspot_x: u32,
    hotspot_y: u32,
    rgba: Vec<u8>,
) -> Option<(u16, u16, u16, u16, Vec<u8>)> {
    if width == 0 || height == 0 || width > 1024 || height > 1024 {
        return None;
    }
    let expected = (width as usize).checked_mul(height as usize)?.checked_mul(4)?;
    if rgba.len() != expected {
        return None;
    }
    let max_dim = u32::from(MAX_NATIVE_CURSOR_DIM);
    if width <= max_dim && height <= max_dim {
        let w = width as u16;
        let h = height as u16;
        let hx = (hotspot_x.min(width.saturating_sub(1))) as u16;
        let hy = (hotspot_y.min(height.saturating_sub(1))) as u16;
        return Some((w, h, hx, hy, rgba));
    }
    let scale = (max_dim as f64 / width.max(height) as f64).min(1.0);
    let dst_w = ((width as f64 * scale).round() as u32).clamp(1, max_dim);
    let dst_h = ((height as f64 * scale).round() as u32).clamp(1, max_dim);
    let src_img = image::RgbaImage::from_raw(width, height, rgba)?;
    let resized = image::imageops::resize(
        &src_img,
        dst_w,
        dst_h,
        image::imageops::FilterType::Triangle,
    );
    let hx = ((hotspot_x as f64 * (dst_w as f64 / width as f64)).round() as u32)
        .min(dst_w.saturating_sub(1)) as u16;
    let hy = ((hotspot_y as f64 * (dst_h as f64 / height as f64)).round() as u32)
        .min(dst_h.saturating_sub(1)) as u16;
    Some((dst_w as u16, dst_h as u16, hx, hy, resized.into_raw()))
}

/// Adds a crisp 1px dark contrast halo `(12, 12, 12, 210)` on transparent neighbors of XOR-invert
/// pixels so hairline monochrome / masked-color XOR cursors stay readable on both dark & white UIs.
pub fn apply_xor_contrast_halo(rgba: &mut [u8], xor_mask: &[bool], w: usize, h: usize) {
    for y in 0..h {
        for x in 0..w {
            let off = (y * w + x) * 4;
            if rgba[off + 3] != 0 {
                continue;
            }
            let y0 = y.saturating_sub(1);
            let y1 = (y + 1).min(h - 1);
            let x0 = x.saturating_sub(1);
            let x1 = (x + 1).min(w - 1);
            let mut touches_xor = false;
            'nbr: for ny in y0..=y1 {
                for nx in x0..=x1 {
                    if xor_mask[ny * w + nx] {
                        touches_xor = true;
                        break 'nbr;
                    }
                }
            }
            if touches_xor {
                rgba[off..off + 4].copy_from_slice(&[12, 12, 12, 210]);
            }
        }
    }
}

/// Decodes a Windows DXGI `IDXGIOutputDuplication::GetFramePointerShape` buffer
/// (`MONOCHROME = 1`, `COLOR = 2`, `MASKED_COLOR = 4`) into a bounded (`<= 128×128`) RGBA8888 bitmap.
pub fn decode_dxgi_pointer_shape_to_rgba(
    shape_type: u32,
    width: u32,
    height: u32,
    pitch: u32,
    data: &[u8],
    hotspot_x: u32,
    hotspot_y: u32,
) -> Option<(u16, u16, u16, u16, Vec<u8>)> {
    if width == 0 || height == 0 || pitch == 0 || width > 1024 || height > 2048 {
        return None;
    }
    match shape_type {
        DXGI_POINTER_SHAPE_MONOCHROME => {
            // DXGI Monochrome encodes AND mask in top half (height/2) and XOR mask in bottom half.
            if height < 2 || !height.is_multiple_of(2) {
                return None;
            }
            let actual_h = height / 2;
            let min_pitch = width.div_ceil(8);
            if pitch < min_pitch {
                return None;
            }
            let total_needed = (pitch as usize).checked_mul(height as usize)?;
            if data.len() < total_needed {
                return None;
            }
            let w_usize = width as usize;
            let h_usize = actual_h as usize;
            let mut rgba = vec![0u8; w_usize.checked_mul(h_usize)?.checked_mul(4)?];
            let mut xor_mask = vec![false; w_usize.checked_mul(h_usize)?];

            for y in 0..h_usize {
                let and_row = y * (pitch as usize);
                let xor_row = (y + h_usize) * (pitch as usize);
                for x in 0..w_usize {
                    let byte_idx = x / 8;
                    let shift = 7 - (x & 7);
                    let and_bit = (data[and_row + byte_idx] >> shift) & 1;
                    let xor_bit = (data[xor_row + byte_idx] >> shift) & 1;
                    let off = (y * w_usize + x) * 4;
                    match (and_bit, xor_bit) {
                        (0, 0) => rgba[off..off + 4].copy_from_slice(&[0, 0, 0, 255]),
                        (0, 1) => rgba[off..off + 4].copy_from_slice(&[255, 255, 255, 255]),
                        (1, 0) => {} // transparent
                        (_, _) => {
                            // XOR-invert pixel (e.g. hairline I-beam / crosshair): render opaque white
                            // and flag for a subtle 1px dark contrast halo on adjacent transparent pixels.
                            rgba[off..off + 4].copy_from_slice(&[255, 255, 255, 255]);
                            xor_mask[y * w_usize + x] = true;
                        }
                    }
                }
            }
            apply_xor_contrast_halo(&mut rgba, &xor_mask, w_usize, h_usize);
            clamp_cursor_rgba_dimensions(width, actual_h, hotspot_x, hotspot_y, rgba)
        }
        DXGI_POINTER_SHAPE_COLOR => {
            if height > 1024 {
                return None;
            }
            let min_pitch = width.checked_mul(4)?;
            if pitch < min_pitch {
                return None;
            }
            let total_needed = (pitch as usize).checked_mul(height as usize)?;
            if data.len() < total_needed {
                return None;
            }
            let w_usize = width as usize;
            let h_usize = height as usize;
            let mut rgba = vec![0u8; w_usize.checked_mul(h_usize)?.checked_mul(4)?];
            for y in 0..h_usize {
                let row_off = y * (pitch as usize);
                for x in 0..w_usize {
                    let src = row_off + x * 4;
                    let dst = (y * w_usize + x) * 4;
                    rgba[dst] = data[src + 2];
                    rgba[dst + 1] = data[src + 1];
                    rgba[dst + 2] = data[src];
                    rgba[dst + 3] = data[src + 3];
                }
            }
            clamp_cursor_rgba_dimensions(width, height, hotspot_x, hotspot_y, rgba)
        }
        DXGI_POINTER_SHAPE_MASKED_COLOR => {
            if height > 1024 {
                return None;
            }
            let min_pitch = width.checked_mul(4)?;
            if pitch < min_pitch {
                return None;
            }
            let total_needed = (pitch as usize).checked_mul(height as usize)?;
            if data.len() < total_needed {
                return None;
            }
            let w_usize = width as usize;
            let h_usize = height as usize;
            let mut rgba = vec![0u8; w_usize.checked_mul(h_usize)?.checked_mul(4)?];
            let mut xor_mask = vec![false; w_usize.checked_mul(h_usize)?];
            for y in 0..h_usize {
                let row_off = y * (pitch as usize);
                for x in 0..w_usize {
                    let src = row_off + x * 4;
                    let dst = (y * w_usize + x) * 4;
                    let b = data[src];
                    let g = data[src + 1];
                    let r = data[src + 2];
                    let mask = data[src + 3];
                    if mask == 0 {
                        // Opaque color pixel
                        rgba[dst..dst + 4].copy_from_slice(&[r, g, b, 255]);
                    } else if r == 0 && g == 0 && b == 0 {
                        // Transparent XOR(0)
                    } else {
                        // Non-zero XOR color pixel: render clearly with high visibility + halo
                        rgba[dst..dst + 4].copy_from_slice(&[r, g, b, 235]);
                        xor_mask[y * w_usize + x] = true;
                    }
                }
            }
            apply_xor_contrast_halo(&mut rgba, &xor_mask, w_usize, h_usize);
            clamp_cursor_rgba_dimensions(width, height, hotspot_x, hotspot_y, rgba)
        }
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeAudioFrame {
    pub seq: u32,
    pub timestamp_ms: u32,
    pub sample_rate: u32,
    pub channels: u8,
    pub codec: AudioCodec,
    pub payload: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioStatusPayload {
    pub allowed: bool,
    pub active: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// Bounded PNG clipboard image transferred over Versyx Native v2 (`0x17` / `0x28`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeClipboardImage {
    pub width: u32,
    pub height: u32,
    pub png_bytes: Vec<u8>,
}

/// Optional host CPU/RAM telemetry emitted periodically over `0x18 HostTelemetry` when negotiated.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostTelemetryPayload {
    pub cpu_percent: f32,
    pub ram_used_mb: u64,
    pub ram_total_mb: u64,
    pub ram_percent: f32,
}

impl HostTelemetryPayload {
    /// Clamps and sanitizes untrusted floats/counters from remote hosts (eliminates NaN/Inf/-0.0).
    pub fn sanitized(self) -> Self {
        let raw_cpu = if self.cpu_percent.is_finite() {
            self.cpu_percent.clamp(0.0, 100.0)
        } else {
            0.0
        };
        let cpu = if raw_cpu == 0.0 { 0.0 } else { raw_cpu };
        let ram_total = self.ram_total_mb.min(16 * 1024 * 1024);
        let ram_used = self.ram_used_mb.min(ram_total);
        let raw_ram_pct = if ram_total == 0 {
            0.0
        } else if self.ram_percent.is_finite() {
            self.ram_percent.clamp(0.0, 100.0)
        } else {
            ((ram_used as f64 / ram_total as f64) * 100.0).clamp(0.0, 100.0) as f32
        };
        let ram_pct = if raw_ram_pct == 0.0 { 0.0 } else { raw_ram_pct };
        Self {
            cpu_percent: cpu,
            ram_used_mb: ram_used,
            ram_total_mb: ram_total,
            ram_percent: ram_pct,
        }
    }
}

/// Optional host-to-client disconnect notice (`0x19`) distinguishing explicit host-owner
/// disconnection (`allow_reconnect: false`) from graceful restarts/reboots (`allow_reconnect: true`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DisconnectNoticePayload {
    pub reason: String,
    #[serde(default)]
    pub allow_reconnect: bool,
}

/// Installation mode reported post-auth by `versyxdesk-host` for 1-click remote update UX.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HostInstallMode {
    Service,
    Standalone,
}

/// Lifecycle phase emitted by `versyxdesk-host` over `0x1B HostUpdateStatus`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HostUpdatePhase {
    Idle,
    Checking,
    Downloading,
    Verifying,
    Installing,
    Restarting,
    UpToDate,
    Failed,
}

impl HostUpdatePhase {
    pub fn is_in_progress(self) -> bool {
        matches!(
            self,
            Self::Checking | Self::Downloading | Self::Verifying | Self::Installing | Self::Restarting
        )
    }
}

/// Client-to-host request (`0x2A`) asking the remote host to check and install the pinned official
/// GitHub Release (`VersyxDesk-Host.exe` + `SHA256SUMS.txt`). Never carries URLs or digests.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostUpdateRequestPayload {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_version: Option<String>,
}

impl HostUpdateRequestPayload {
    /// Validates and canonicalizes `target_version` as a stable (non-prerelease) SemVer string.
    pub fn validated(self) -> Result<Self, String> {
        let clean = match self.target_version {
            Some(raw) => {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    None
                } else {
                    if trimmed.len() > 64 || trimmed.contains('+') {
                        return Err(format!(
                            "Invalid target version \"{trimmed}\" (expected stable SemVer without build metadata such as 0.1.10)."
                        ));
                    }
                    let sv = crate::semver::SemVer::parse(trimmed).ok_or_else(|| {
                        format!("Invalid target version \"{trimmed}\" (expected stable SemVer such as 0.1.10).")
                    })?;
                    if sv.is_prerelease() {
                        return Err(format!(
                            "Refusing prerelease target version \"{trimmed}\" for remote host self-update."
                        ));
                    }
                    Some(sv.to_string())
                }
            }
            None => None,
        };
        Ok(Self {
            target_version: clean,
        })
    }
}

/// Host-to-client progress update (`0x1B`) emitted during 1-click remote host self-updates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostUpdateStatusPayload {
    pub phase: HostUpdatePhase,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_version: Option<String>,
    #[serde(default)]
    pub downloaded_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

fn sanitize_update_text(raw: Option<String>, max_chars: usize) -> Option<String> {
    let raw = raw?;
    let filtered: String = raw
        .chars()
        .filter(|c| {
            !c.is_control()
                && !matches!(
                    c,
                    '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
                )
        })
        .collect();
    let cleaned: String = filtered.trim().chars().take(max_chars).collect();
    if cleaned.is_empty() {
        None
    } else {
        Some(cleaned)
    }
}

fn sanitize_update_version(raw: Option<String>) -> Option<String> {
    let raw = raw?;
    let cleaned: String = raw
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+' | '_'))
        .take(32)
        .collect();
    if cleaned.is_empty() {
        None
    } else {
        Some(cleaned)
    }
}

impl HostUpdateStatusPayload {
    /// Bounds sizes and strips control/BiDi characters from untrusted remote status payloads.
    pub fn sanitized(self) -> Self {
        let total_bytes = self
            .total_bytes
            .filter(|&n| n > 0)
            .map(|n| n.min(crate::semver::MAX_BINARY_BYTES));
        let downloaded_bytes = match total_bytes {
            Some(total) => self.downloaded_bytes.min(total),
            None => self.downloaded_bytes.min(crate::semver::MAX_BINARY_BYTES),
        };
        Self {
            phase: self.phase,
            target_version: sanitize_update_version(self.target_version),
            downloaded_bytes,
            total_bytes,
            message: sanitize_update_text(self.message, 240),
            error: sanitize_update_text(self.error, 240),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MoveRect {
    pub src_x: i32,
    pub src_y: i32,
    pub dst_x: i32,
    pub dst_y: i32,
    pub w: u32,
    pub h: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirtyTile {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
    pub encoding: TileEncoding,
    pub payload: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeFrameUpdate {
    pub seq: u64,
    pub width: u32,
    pub height: u32,
    pub monitor_index: u32,
    pub moves: Vec<MoveRect>,
    pub tiles: Vec<DirtyTile>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerHelloPayload {
    pub version: u16,
    #[serde(default)]
    pub host_name: String,
    pub nonce: [u8; 32],
    #[serde(default)]
    pub monitors: Vec<MonitorInfo>,
    #[serde(default)]
    pub active_monitor: u32,
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientAuthPayload {
    pub hmac_sha256: [u8; 32],
    #[serde(default)]
    pub client_nonce: [u8; 32],
    pub client_name: String,
    pub preferred_quality: u8,
    /// True on clients that understand `0x15 AudioFrame`, `0x16 AudioStatus`, and `0x27 SetAudio`.
    /// Omitted (defaults to `false`) on legacy `<= v0.1.6` clients so hosts never emit unknown tags.
    #[serde(default)]
    pub audio_capable: bool,
    /// Whether this client requests audio streaming immediately after authentication.
    #[serde(default)]
    pub enable_audio: bool,
    /// True on clients that understand `0x17 ClipboardImageUpdate` and `0x28 ClipboardImageSet`.
    /// Omitted (defaults to `false`) on legacy `<= v0.1.7` clients so hosts never emit unknown tags.
    #[serde(default)]
    pub clipboard_image_capable: bool,
    /// True on clients that understand `0x18 HostTelemetry` packets.
    #[serde(default)]
    pub telemetry_capable: bool,
    /// True on clients that understand `0x29 UiTreeRequest` / `0x1A UiTreeResponse` packets.
    /// Omitted (defaults to `false`) on legacy `<= v0.1.8` clients so hosts never emit unknown tags.
    #[serde(default)]
    pub ui_automation_capable: bool,
    /// True on clients that understand `0x2A HostUpdateRequest` / `0x1B HostUpdateStatus` packets.
    /// Omitted (defaults to `false`) on legacy `<= v0.1.9` clients so hosts never emit unknown tags.
    #[serde(default)]
    pub remote_update_capable: bool,
    /// True on clients that understand `0x1C CursorShapeUpdate` packets.
    /// Omitted (defaults to `false`) on legacy `<= v0.1.13` clients so hosts never emit unknown tags.
    #[serde(default)]
    pub cursor_shape_capable: bool,
    /// True on clients that understand `0x2B SubscribeMonitors` and `0x2C MonitorMouseEvent`.
    /// Omitted (defaults to `false`) on legacy `<= v0.1.13` clients.
    #[serde(default)]
    pub multi_monitor_capable: bool,
    /// True on clients that understand `0x1D..=0x1F` and `0x2D..=0x30` bidirectional chunked transfers.
    /// Omitted (defaults to `false`) on legacy `<= v0.1.15` clients.
    #[serde(default)]
    pub file_transfer_v2_capable: bool,
    /// True on clients that understand `0x31 PowerActionRequest` and `0x40 PowerActionResult`.
    /// Omitted (defaults to `false`) on legacy `<= v0.1.15` clients.
    #[serde(default)]
    pub power_actions_capable: bool,
    /// True on clients that understand `0x32 DisplayModeRequest` and `0x42 DisplayModeResponse`.
    /// Omitted (defaults to `false`) on legacy `<= v0.1.16` clients.
    #[serde(default)]
    pub display_mode_capable: bool,
    /// True on clients that understand `0x33 PrivacyCurtainRequest` and `0x43 PrivacyCurtainStatus`.
    /// Omitted (defaults to `false`) on legacy `<= v0.1.16` clients.
    #[serde(default)]
    pub privacy_curtain_capable: bool,
    /// True on clients that understand `0x41 AuthPending` during Attended "Knock to Connect".
    /// Omitted (defaults to `false`) on legacy `<= v0.1.16` clients.
    #[serde(default)]
    pub auth_pending_capable: bool,
    /// True on clients that can decode `0x44 VideoFrame` H.264 Annex-B streams via Media Foundation.
    /// Omitted (defaults to `false`) on legacy `<= v0.1.16` clients.
    #[serde(default)]
    pub video_h264_capable: bool,
    /// True on clients that have an HEVC (H.265) decoder MFT available for `0x44 VideoFrame`.
    /// Omitted (defaults to `false`) on legacy `<= v0.1.16` clients.
    #[serde(default)]
    pub video_hevc_capable: bool,
    /// True on clients that can decode simultaneous `0x44 VideoFrame` streams for subscribed
    /// secondary monitors (`monitor_index != primary_monitor`). Omitted (`false`) on `<= v0.1.25`
    /// clients so hosts keep sending `0x10 FrameUpdate` tiles on secondary displays for legacy peers.
    #[serde(default)]
    pub multi_monitor_video_capable: bool,
    /// True on clients that support `0x36 RelativeMouseEvent` raw relative mouse lock mode.
    /// Omitted (`false`) on legacy `<= v0.1.25` clients.
    #[serde(default)]
    pub relative_mouse_capable: bool,
    /// True on clients that can send `0x37 PenEvent` Windows Ink stylus events.
    /// Omitted (`false`) on legacy `<= v0.1.25` clients.
    #[serde(default)]
    pub pen_input_capable: bool,
    /// True on clients that can send `0x38 PinchGestureEvent` high-precision trackpad gestures.
    /// Omitted (`false`) on legacy `<= v0.1.25` clients.
    #[serde(default)]
    pub precision_gesture_capable: bool,
    /// True on clients that understand `0x39 AnnotationEvent`, `0x3A SupportChatMessage`,
    /// `0x47 AnnotationStatus`, and `0x48 SupportChatEvent`. Omitted (`false`) on `<= v0.1.26`.
    #[serde(default)]
    pub attended_support_capable: bool,
    /// True on clients that understand `0x3B ShellControl`, `0x3C ShellInput`,
    /// `0x49 ShellOutput`, and `0x4A ShellEvent`. Omitted (`false`) on `<= v0.1.27`.
    #[serde(default)]
    pub remote_shell_capable: bool,
    /// True on clients that understand `0x3D FileBrowserRequest`, `0x4B FileBrowserResponse`,
    /// recursive folder relative paths, and resumable chunked sync fields. Omitted (`false`) on `<= v0.1.27`.
    #[serde(default)]
    pub file_browser_capable: bool,
    /// True on clients that can transmit `0x3F TouchEvent` native multi-touch frames.
    /// Omitted (`false`) on legacy `<= v0.2.0` clients.
    #[serde(default)]
    pub touch_input_capable: bool,
    /// True on clients that can transmit `0x3E GamepadEvent` and handle `0x4C GamepadStatus`.
    /// Omitted (`false`) on legacy `<= v0.2.0` clients.
    #[serde(default)]
    pub gamepad_capable: bool,
    /// True on clients that understand cellular-friendly ABR bounds (`minBitrateKbps`, `maxFps`,
    /// `keyframeIntervalSecs`, `lowBandwidthProfile`) on `0x34`/`0x45`. Omitted (`false`) on `<= v0.2.0`.
    #[serde(default)]
    pub mobile_abr_capable: bool,
}

/// Role / capability preset for a host access token (primary Owner or scoped guest/agent token).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TokenRole {
    #[default]
    Owner,
    ViewOnly,
    SupportGuest,
    AiAgent,
    Custom,
}

impl TokenRole {
    pub fn label(self) -> &'static str {
        match self {
            Self::Owner => "Owner",
            Self::ViewOnly => "View-Only",
            Self::SupportGuest => "Support Guest",
            Self::AiAgent => "AI Agent",
            Self::Custom => "Custom",
        }
    }

    pub fn short_badge(self) -> &'static str {
        match self {
            Self::Owner => "Owner",
            Self::ViewOnly => "View-Only",
            Self::SupportGuest => "Guest",
            Self::AiAgent => "AI Agent",
            Self::Custom => "Scoped",
        }
    }
}

/// Per-token capability mask intersected (`&&`) with live host-global permission toggles.
/// Enforced strictly server-side on `versyxdesk-host` for every inbound & outbound packet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenPermissions {
    #[serde(default)]
    pub allow_input: bool,
    #[serde(default)]
    pub allow_clipboard: bool,
    #[serde(default)]
    pub allow_files: bool,
    #[serde(default)]
    pub allow_audio: bool,
    #[serde(default)]
    pub allow_ui_automation: bool,
    #[serde(default)]
    pub allow_display_resize: bool,
    #[serde(default)]
    pub allow_privacy_curtain: bool,
    #[serde(default)]
    pub allow_power_actions: bool,
    #[serde(default)]
    pub allow_remote_update: bool,
    /// Strictly `Owner`-only unless explicitly granted; intersected with opt-in host `allow_remote_shell`.
    #[serde(default)]
    pub allow_remote_shell: bool,
    /// Strictly `Owner`-only unless explicitly granted; intersected with opt-in host `allow_file_browser` & `allow_files`.
    #[serde(default)]
    pub allow_file_browser: bool,
    /// Strictly primary `Owner`-only; intersected with opt-in host `allow_gamepad` & `allow_input`.
    #[serde(default)]
    pub allow_gamepad: bool,
    /// When `true`, forces Attended "Knock to Connect" approval for this token even if the host's
    /// global `require_approval_to_connect` toggle is off.
    #[serde(default)]
    pub require_approval: bool,
}

impl Default for TokenPermissions {
    fn default() -> Self {
        Self::owner()
    }
}

impl TokenPermissions {
    pub const fn owner() -> Self {
        Self {
            allow_input: true,
            allow_clipboard: true,
            allow_files: true,
            allow_audio: true,
            allow_ui_automation: true,
            allow_display_resize: true,
            allow_privacy_curtain: true,
            allow_power_actions: true,
            allow_remote_update: true,
            allow_remote_shell: true,
            allow_file_browser: true,
            allow_gamepad: true,
            require_approval: false,
        }
    }

    pub const fn view_only() -> Self {
        Self {
            allow_input: false,
            allow_clipboard: false,
            allow_files: false,
            allow_audio: true,
            allow_ui_automation: false,
            allow_display_resize: false,
            allow_privacy_curtain: false,
            allow_power_actions: false,
            allow_remote_update: false,
            allow_remote_shell: false,
            allow_file_browser: false,
            allow_gamepad: false,
            require_approval: false,
        }
    }

    pub const fn support_guest() -> Self {
        Self {
            allow_input: true,
            allow_clipboard: true,
            allow_files: true,
            allow_audio: true,
            allow_ui_automation: false,
            allow_display_resize: false,
            allow_privacy_curtain: false,
            allow_power_actions: false,
            allow_remote_update: false,
            allow_remote_shell: false,
            allow_file_browser: false,
            allow_gamepad: false,
            require_approval: true,
        }
    }

    pub const fn ai_agent() -> Self {
        Self {
            allow_input: true,
            allow_clipboard: true,
            allow_files: true,
            allow_audio: false,
            allow_ui_automation: true,
            allow_display_resize: false,
            allow_privacy_curtain: false,
            allow_power_actions: false,
            allow_remote_update: false,
            allow_remote_shell: false,
            allow_file_browser: false,
            allow_gamepad: false,
            require_approval: false,
        }
    }

    pub const fn for_role(role: TokenRole) -> Self {
        match role {
            TokenRole::Owner => Self::owner(),
            TokenRole::ViewOnly => Self::view_only(),
            TokenRole::SupportGuest => Self::support_guest(),
            TokenRole::AiAgent => Self::ai_agent(),
            TokenRole::Custom => Self::view_only(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthResultPayload {
    pub ok: bool,
    pub message: String,
    #[serde(default)]
    pub server_hmac: [u8; 32],
    /// Post-auth host metadata (never leaked before client proves possession of access token).
    #[serde(default)]
    pub host_name: String,
    #[serde(default)]
    pub host_version: String,
    #[serde(default)]
    pub monitors: Vec<MonitorInfo>,
    #[serde(default)]
    pub active_monitor: u32,
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
    /// Post-auth audio capability & host permission metadata (defaults to false on legacy hosts).
    #[serde(default)]
    pub audio_supported: bool,
    #[serde(default)]
    pub audio_allowed: bool,
    #[serde(default)]
    pub audio_sample_rate: u32,
    #[serde(default)]
    pub audio_channels: u8,
    /// Post-auth rich clipboard image capability (`0x17` / `0x28`, defaults to false on `<= v0.1.7` hosts).
    #[serde(default)]
    pub clipboard_image_supported: bool,
    /// Post-auth optional host CPU/RAM telemetry capability (`0x18`, defaults to false on `<= v0.1.7` or `--no-telemetry` hosts).
    #[serde(default)]
    pub telemetry_supported: bool,
    /// Post-auth Windows UI Automation capability (`0x29` / `0x1A`, defaults to false on `<= v0.1.8` hosts).
    #[serde(default)]
    pub ui_automation_supported: bool,
    /// Whether host-side UI Automation inspection is currently allowed at auth time.
    #[serde(default)]
    pub ui_automation_allowed: bool,
    /// Post-auth 1-click remote host self-update capability (`0x2A` / `0x1B`, defaults to false on `<= v0.1.9` hosts).
    #[serde(default)]
    pub remote_update_supported: bool,
    /// Whether the host owner has opted into remote host self-updates (`allowRemoteUpdate`, default false).
    #[serde(default)]
    pub remote_update_allowed: bool,
    /// Optional host runtime mode (`"service"` or `"standalone"`) for UI clarity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_install_mode: Option<String>,
    /// Post-auth remote cursor shape sync capability (`0x1C CursorShapeUpdate`, defaults to false on `<= v0.1.13` hosts).
    #[serde(default)]
    pub cursor_shape_supported: bool,
    /// Post-auth simultaneous multi-monitor multiplexing capability (`0x2B`/`0x2C`, defaults to false on `<= v0.1.13` hosts).
    #[serde(default)]
    pub multi_monitor_supported: bool,
    /// Post-auth bidirectional chunked file transfer capability (`0x1D..=0x1F` / `0x2D..=0x30`, defaults to false on `<= v0.1.15` hosts).
    #[serde(default)]
    pub file_transfer_v2_supported: bool,
    /// Maximum single-file byte limit advertised by the host for chunked v2 transfers (0 on legacy hosts).
    #[serde(default)]
    pub max_chunked_file_bytes: u64,
    /// Post-auth remote power action capability (`0x31`/`0x40`, defaults to false on `<= v0.1.15` hosts).
    #[serde(default)]
    pub power_actions_supported: bool,
    /// Whether the host owner has opted into remote power actions (`allowPowerActions`, default false).
    #[serde(default)]
    pub power_actions_allowed: bool,
    /// Optional post-auth primary LAN MAC address hint (`AA:BB:CC:DD:EE:FF`) for 1-click Wake-on-LAN
    /// configuration. Strictly post-auth (NEVER disclosed in `ServerHello`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_mac_address: Option<String>,
    /// Post-auth dynamic display resolution/DPI capability (`0x32`/`0x42`, defaults to false on `<= v0.1.16` hosts).
    #[serde(default)]
    pub display_resize_supported: bool,
    /// Whether the host owner has opted into remote display resizing (`allowDisplayResize`, default false).
    #[serde(default)]
    pub display_resize_allowed: bool,
    /// Optional post-auth headless / Virtual Display Driver (VDD) status. Strictly post-auth.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub headless_display: Option<HeadlessDisplayStatus>,
    /// Post-auth Privacy Curtain capability (`0x33`/`0x43`, defaults to false on `<= v0.1.16` hosts).
    #[serde(default)]
    pub privacy_curtain_supported: bool,
    /// Whether the host owner has opted into Privacy Curtain Mode (`allowPrivacyCurtain`, default false).
    #[serde(default)]
    pub privacy_curtain_allowed: bool,
    /// Whether Privacy Curtain blackout overlay is currently active on the host.
    #[serde(default)]
    pub privacy_curtain_active: bool,
    /// Whether physical local mouse/keyboard suppression is currently active alongside the curtain.
    #[serde(default)]
    pub privacy_curtain_local_input_locked: bool,
    /// Post-auth H.264 video codec capability (`0x34`/`0x44`/`0x45`, defaults to false on `<= v0.1.16`).
    #[serde(default)]
    pub video_h264_supported: bool,
    /// Post-auth hardware-only HEVC (H.265) video encoder capability (defaults to false).
    #[serde(default)]
    pub video_hevc_supported: bool,
    /// Post-auth simultaneous multi-monitor hardware video streaming capability (`0x44 VideoFrame`
    /// on subscribed secondary displays, defaults to `false` on `<= v0.1.25` hosts).
    #[serde(default)]
    pub multi_monitor_video_supported: bool,
    /// Optional sanitized display name of the host's active/preferred video encoder MFT.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video_encoder_name: Option<String>,
    /// Post-auth scoped token metadata (strictly post-auth; never sent in `ServerHello` or `0x41`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_role: Option<TokenRole>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_expires_at: Option<String>,
    /// Effective input/clipboard/files permissions after intersecting host globals with token scope.
    /// `None` on legacy `<= v0.1.21` hosts (interpreted as allowed).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_allowed: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clipboard_allowed: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files_allowed: Option<bool>,
    /// Post-auth native top-level Window Control capability (`0x35`/`0x46`, defaults to false on `<= v0.1.23` hosts).
    #[serde(default)]
    pub window_control_supported: bool,
    /// Post-auth raw relative mouse lock capability (`0x36 RelativeMouseEvent`, defaults to false on `<= v0.1.25` hosts).
    #[serde(default)]
    pub relative_mouse_supported: bool,
    /// Post-auth Windows Ink stylus pen injection capability (`0x37 PenEvent`, defaults to false on `<= v0.1.25` hosts).
    #[serde(default)]
    pub pen_input_supported: bool,
    /// Post-auth trackpad pinch gesture injection capability (`0x38 PinchGestureEvent`, defaults to false on `<= v0.1.25` hosts).
    #[serde(default)]
    pub precision_gesture_supported: bool,
    /// Post-auth click-through laser pointer / annotation overlay capability (`0x39`/`0x47`, defaults to false on `<= v0.1.26`).
    #[serde(default)]
    pub annotations_supported: bool,
    /// Whether on-screen annotations are currently allowed for this client (false for `AiAgent` or when host disables attended support).
    #[serde(default)]
    pub annotations_allowed: bool,
    /// Post-auth Host ↔ Client ephemeral support chat capability (`0x3A`/`0x48`, defaults to false on `<= v0.1.26`).
    #[serde(default)]
    pub support_chat_supported: bool,
    /// Whether Host ↔ Client support chat is currently allowed for this client (false for `AiAgent` or when host disables attended support).
    #[serde(default)]
    pub support_chat_allowed: bool,
    /// Post-auth ConPTY Integrated Remote Shell capability (`0x3B`/`0x3C`/`0x49`/`0x4A`, defaults to false on `<= v0.1.27`).
    #[serde(default)]
    pub remote_shell_supported: bool,
    /// Whether ConPTY Remote Shell is currently allowed for this client (requires opt-in host policy & Owner scope; never `AiAgent`).
    #[serde(default)]
    pub remote_shell_allowed: bool,
    /// Post-auth Remote File Browser, recursive folder streaming & resumable sync capability (`0x3D`/`0x4B`, defaults to false on `<= v0.1.27`).
    #[serde(default)]
    pub file_browser_supported: bool,
    /// Whether arbitrary directory browsing via `0x3D`/`0x4B` is currently allowed (requires opt-in host `allow_file_browser`, `allow_files`, and Owner scope).
    #[serde(default)]
    pub file_browser_allowed: bool,
    /// Post-auth native multi-touch (`0x3F TouchEvent`) injection capability (strictly human-only; false for `AiAgent` and `<= v0.2.0` hosts).
    #[serde(default)]
    pub touch_input_supported: bool,
    /// Post-auth virtual Xbox 360 gamepad (`0x3E`/`0x4C`) capability (strictly primary Owner-only; false on `<= v0.2.0` hosts).
    #[serde(default)]
    pub gamepad_supported: bool,
    /// Whether virtual gamepad forwarding is currently enabled by the host owner (`allowGamepad`, default false).
    #[serde(default)]
    pub gamepad_allowed: bool,
    /// Whether the optional ViGEmBus driver was detected on the host (disclosed strictly post-auth to primary Owners only).
    #[serde(default)]
    pub gamepad_driver_available: bool,
    /// Post-auth cellular-friendly ABR bounds (`0x34`/`0x45` low-bandwidth floor/FPS/GOP) support.
    #[serde(default)]
    pub mobile_abr_supported: bool,
}

/// Client-to-host Window Control action (`0x35 WindowControlRequest`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum WindowControlAction {
    List,
    Focus { hwnd: u64 },
}

/// Client-to-host Window Control request payload (`0x35`, max 256 B JSON).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowControlRequestPayload {
    pub request_id: u64,
    #[serde(flatten)]
    pub action: WindowControlAction,
}

impl WindowControlRequestPayload {
    pub fn validated(self) -> Result<Self, String> {
        if let WindowControlAction::Focus { hwnd } = self.action
            && hwnd == 0
        {
            return Err("WindowControlRequest Focus requires a non-zero hwnd.".into());
        }
        Ok(self)
    }
}

/// Host-to-client Window Control response payload (`0x46`, max 16 KiB JSON, max 32 windows).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowControlResponsePayload {
    pub request_id: u64,
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub windows: Vec<RemoteWindowInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focused_hwnd: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl WindowControlResponsePayload {
    pub fn sanitized(mut self) -> Self {
        self.windows.retain(|w| w.hwnd != 0);
        self.windows.truncate(MAX_REMOTE_WINDOWS);
        for w in &mut self.windows {
            w.title = crate::desktop::coop::sanitize_single_line_text(&w.title, 120);
            w.process_name = w
                .process_name
                .as_deref()
                .map(|s| crate::desktop::coop::sanitize_single_line_text(s, 64))
                .filter(|s| !s.is_empty());
            w.rect = ScreenRegion {
                x: w.rect.x.min(MAX_NATIVE_FB_WIDTH),
                y: w.rect.y.min(MAX_NATIVE_FB_HEIGHT),
                width: w.rect.width.min(MAX_NATIVE_FB_WIDTH),
                height: w.rect.height.min(MAX_NATIVE_FB_HEIGHT),
            };
        }
        if self.focused_hwnd == Some(0) {
            self.focused_hwnd = None;
        }
        self.error = self
            .error
            .as_deref()
            .map(|s| crate::desktop::coop::sanitize_single_line_text(s, 300))
            .filter(|s| !s.is_empty());
        // Fit strictly within MAX_WINDOW_CONTROL_RESPONSE_BYTES so multi-byte CJK/emoji window
        // titles can never cause writer_task to drop the session.
        while serde_json::to_vec(&self)
            .map(|b| b.len() > MAX_WINDOW_CONTROL_RESPONSE_BYTES)
            .unwrap_or(true)
        {
            match self.windows.pop() {
                Some(popped) => {
                    if self.focused_hwnd == Some(popped.hwnd) {
                        self.focused_hwnd = None;
                    }
                }
                None => break,
            }
        }
        self
    }
}

/// Client-to-host simultaneous multi-monitor subscription list (`0x2B`).
/// Deduplicated and capped at [`MAX_SUBSCRIBED_MONITORS`] (`4`) displays.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubscribeMonitorsPayload {
    #[serde(default)]
    pub monitors: Vec<u32>,
}

impl SubscribeMonitorsPayload {
    pub fn new(monitors: Vec<u32>) -> Self {
        let mut out = Vec::with_capacity(monitors.len().min(MAX_SUBSCRIBED_MONITORS));
        for m in monitors {
            if !out.contains(&m) {
                out.push(m);
                if out.len() >= MAX_SUBSCRIBED_MONITORS {
                    break;
                }
            }
        }
        Self { monitors: out }
    }

    pub fn sanitized(&self) -> Vec<u32> {
        Self::new(self.monitors.clone()).monitors
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MonitorsChangedPayload {
    pub monitors: Vec<MonitorInfo>,
    pub active_monitor: u32,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileTransferAckPayload {
    pub filename: String,
    pub ok: bool,
    pub saved_path: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileTransferDirection {
    Upload,
    Download,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileTransferPhase {
    Accepted,
    Progress,
    Completed,
    Cancelled,
    Failed,
}

/// Entry representing a single regular file inside the host's `VersyxDesk Transfers` directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteFileEntry {
    pub name: String,
    pub size: u64,
    #[serde(default)]
    pub modified_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileListRequestPayload {
    pub request_id: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileListResponsePayload {
    pub request_id: u64,
    pub ok: bool,
    #[serde(default)]
    pub files: Vec<RemoteFileEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transfers_dir: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl FileListResponsePayload {
    pub fn sanitized(self) -> Self {
        let mut clean_files = Vec::with_capacity(self.files.len().min(MAX_REMOTE_FILE_LIST_ENTRIES));
        for entry in self.files.into_iter().take(MAX_REMOTE_FILE_LIST_ENTRIES) {
            if entry.size > MAX_CHUNKED_FILE_BYTES {
                continue;
            }
            if let Ok(name) = sanitize_native_filename(&entry.name) {
                clean_files.push(RemoteFileEntry {
                    name,
                    size: entry.size,
                    modified_ms: entry.modified_ms.max(0),
                });
            }
        }
        Self {
            request_id: self.request_id,
            ok: self.ok,
            files: clean_files,
            transfers_dir: sanitize_update_text(self.transfers_dir, 260),
            error: sanitize_update_text(self.error, 240),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileTransferBeginPayload {
    pub transfer_id: u64,
    pub direction: FileTransferDirection,
    pub filename: String,
    #[serde(default)]
    pub total_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    /// Optional forward-slash relative path for recursive folder transfers (`MyFolder/sub/file.txt`).
    /// Never sent to legacy `<= v0.1.27` hosts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relative_path: Option<String>,
    /// Optional target/source remote directory for opt-in Remote File Browser transfers.
    /// Rejected by host unless `allow_file_browser` is enabled and token is Owner-scoped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_dir: Option<String>,
    /// Optional deterministic 32..=64 hex resume key enabling `.vxd-resume-<32hex>.part` continuity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume_key: Option<String>,
    /// Optional client-requested byte offset (multiple of `FILE_CHUNK_SIZE`) for resumable downloads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume_offset: Option<u64>,
    /// Optional 64-hex SHA-256 of bytes `[0..resume_offset]` for resumable download verification.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume_prefix_sha256: Option<String>,
}

fn sanitize_hex_sha256(raw: Option<String>) -> Option<String> {
    let raw = raw?;
    let trimmed = raw.trim();
    if trimmed.len() == 64 && trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(trimmed.to_ascii_lowercase())
    } else {
        None
    }
}

/// Validates an optional deterministic resumable transfer key (`32..=64` ASCII hex characters).
pub fn sanitize_resume_key(raw: Option<String>) -> Result<Option<String>, String> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if !(32..=64).contains(&trimmed.len()) || !trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("Invalid resume key in FileTransferBegin.".into());
    }
    Ok(Some(trimmed.to_ascii_lowercase()))
}

impl FileTransferBeginPayload {
    pub fn validated(self) -> Result<Self, String> {
        if self.transfer_id == 0 {
            return Err("FileTransferBegin requires non-zero transfer_id.".into());
        }
        let is_extended = self
            .remote_dir
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty())
            || self
                .relative_path
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty());
        let clean_name = if is_extended {
            validate_strict_windows_segment(&self.filename)?
        } else {
            sanitize_native_filename(&self.filename)?
        };
        if self.total_bytes > MAX_CHUNKED_FILE_BYTES {
            return Err(format!(
                "File exceeds maximum chunked transfer size of {} MiB.",
                MAX_CHUNKED_FILE_BYTES / (1024 * 1024)
            ));
        }
        let clean_sha = match self.sha256 {
            None => None,
            Some(ref s) if s.trim().is_empty() => None,
            Some(s) => Some(
                sanitize_hex_sha256(Some(s))
                    .ok_or_else(|| "Invalid SHA-256 digest in FileTransferBegin.".to_string())?,
            ),
        };
        let clean_rel = match self.relative_path {
            None => None,
            Some(ref s) if s.trim().is_empty() => None,
            Some(s) => {
                let segs = sanitize_native_relative_path(&s)?;
                if segs.last().map(String::as_str) != Some(clean_name.as_str()) {
                    return Err(
                        "FileTransferBegin relativePath leaf segment must match filename.".into(),
                    );
                }
                Some(segs.join("/"))
            }
        };
        let clean_remote_dir = match self.remote_dir {
            None => None,
            Some(ref s) if s.trim().is_empty() => None,
            Some(s) => Some(sanitize_remote_browse_path(&s)?),
        };
        let clean_resume_key = sanitize_resume_key(self.resume_key)?;
        let clean_resume_offset = match self.resume_offset {
            None => None,
            // Preserve explicit `Some(0)` on Upload with `resume_key` as a force-fresh reset signal
            // (instructing host to discard any mismatched `.vxd-resume-*.part` and start from byte 0).
            Some(0) => {
                if self.direction == FileTransferDirection::Upload && clean_resume_key.is_some() {
                    Some(0)
                } else {
                    None
                }
            }
            Some(off) => {
                if off > MAX_CHUNKED_FILE_BYTES
                    || (off % FILE_CHUNK_SIZE as u64) != 0
                    || ((self.direction == FileTransferDirection::Upload || self.total_bytes > 0)
                        && off > self.total_bytes)
                {
                    return Err(
                        "Invalid resumeOffset in FileTransferBegin (must be 256 KiB aligned and <= totalBytes)."
                            .into(),
                    );
                }
                Some(off)
            }
        };
        let clean_resume_prefix_sha = match self.resume_prefix_sha256 {
            None => None,
            Some(ref s) if s.trim().is_empty() => None,
            Some(s) => Some(
                sanitize_hex_sha256(Some(s))
                    .ok_or_else(|| "Invalid resumePrefixSha256 in FileTransferBegin.".to_string())?,
            ),
        };
        let has_nonzero_resume = clean_resume_offset.is_some_and(|off| off > 0);
        if has_nonzero_resume && clean_resume_prefix_sha.is_none() {
            return Err("FileTransferBegin resumeOffset requires resumePrefixSha256.".into());
        }
        if !has_nonzero_resume && clean_resume_prefix_sha.is_some() {
            return Err(
                "FileTransferBegin resumePrefixSha256 requires a non-zero resumeOffset.".into(),
            );
        }
        Ok(Self {
            transfer_id: self.transfer_id,
            direction: self.direction,
            filename: clean_name,
            total_bytes: self.total_bytes,
            sha256: clean_sha,
            relative_path: clean_rel,
            remote_dir: clean_remote_dir,
            resume_key: clean_resume_key,
            resume_offset: clean_resume_offset,
            resume_prefix_sha256: clean_resume_prefix_sha,
        })
    }
}

/// Binary file chunk wire frame (`0x1E FileChunkData` / `0x2F FileChunkUpload`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileChunkPayload {
    pub transfer_id: u64,
    pub seq: u32,
    pub offset: u64,
    pub eof: bool,
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileTransferEventPayload {
    pub transfer_id: u64,
    pub direction: FileTransferDirection,
    pub phase: FileTransferPhase,
    pub filename: String,
    #[serde(default)]
    pub bytes_transferred: u64,
    #[serde(default)]
    pub total_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saved_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Authoritative chunk-aligned resume offset (`0` or `Some(N)` when resuming from partial `.part` data).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume_offset: Option<u64>,
    /// Lowercase 64-hex SHA-256 of the host's existing `[0..resume_offset]` partial bytes (upload resume verification).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume_prefix_sha256: Option<String>,
}

impl FileTransferEventPayload {
    pub fn sanitized(self) -> Self {
        let total = self.total_bytes.min(MAX_CHUNKED_FILE_BYTES);
        let transferred = if total > 0 {
            self.bytes_transferred.min(total)
        } else {
            self.bytes_transferred.min(MAX_CHUNKED_FILE_BYTES)
        };
        let safe_name = sanitize_native_filename(&self.filename)
            .unwrap_or_else(|_| sanitize_update_text(Some(self.filename), 200).unwrap_or_else(|| "file".into()));
        let safe_resume_offset = self.resume_offset.filter(|&off| {
            off <= MAX_CHUNKED_FILE_BYTES
                && (off % FILE_CHUNK_SIZE as u64) == 0
                && (total == 0 || off <= total)
        });
        let safe_resume_prefix_sha = if safe_resume_offset.is_some_and(|off| off > 0) {
            sanitize_hex_sha256(self.resume_prefix_sha256)
        } else {
            None
        };
        Self {
            transfer_id: self.transfer_id,
            direction: self.direction,
            phase: self.phase,
            filename: safe_name,
            bytes_transferred: transferred,
            total_bytes: total,
            sha256: sanitize_hex_sha256(self.sha256),
            saved_path: sanitize_update_text(self.saved_path, 320),
            error: sanitize_update_text(self.error, 240),
            resume_offset: safe_resume_offset,
            resume_prefix_sha256: safe_resume_prefix_sha,
        }
    }
}

/// Allowlisted Windows shell flavors launchable through ConPTY (`0x3B ShellControl::Open`).
/// Strictly enumerated so clients can never supply arbitrary executable paths.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RemoteShellKind {
    #[default]
    PowerShell,
    WindowsPowerShell,
    Cmd,
}

impl RemoteShellKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::PowerShell => "PowerShell",
            Self::WindowsPowerShell => "Windows PowerShell",
            Self::Cmd => "Command Prompt",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::PowerShell => "PowerShell",
            Self::WindowsPowerShell => "WinPS",
            Self::Cmd => "CMD",
        }
    }
}

/// Client-to-host ConPTY Remote Shell lifecycle & resize message (`0x3B`, max 1 KiB JSON).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum ShellControlPayload {
    #[serde(rename_all = "camelCase")]
    Open {
        shell_id: u32,
        #[serde(default)]
        kind: RemoteShellKind,
        cols: u16,
        rows: u16,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        initial_cwd: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    Resize {
        shell_id: u32,
        cols: u16,
        rows: u16,
    },
    #[serde(rename_all = "camelCase")]
    Close { shell_id: u32 },
}

impl ShellControlPayload {
    pub fn validated(self) -> Result<Self, String> {
        match self {
            Self::Open {
                shell_id,
                kind,
                cols,
                rows,
                initial_cwd,
            } => {
                if shell_id == 0 {
                    return Err("ShellControl Open requires non-zero shell_id.".into());
                }
                let clean_cwd = match initial_cwd {
                    None => None,
                    Some(ref s) if s.trim().is_empty() => None,
                    Some(s) => Some(sanitize_remote_browse_path(&s)?),
                };
                Ok(Self::Open {
                    shell_id,
                    kind,
                    cols: cols.clamp(SHELL_MIN_COLS, SHELL_MAX_COLS),
                    rows: rows.clamp(SHELL_MIN_ROWS, SHELL_MAX_ROWS),
                    initial_cwd: clean_cwd,
                })
            }
            Self::Resize {
                shell_id,
                cols,
                rows,
            } => {
                if shell_id == 0 {
                    return Err("ShellControl Resize requires non-zero shell_id.".into());
                }
                Ok(Self::Resize {
                    shell_id,
                    cols: cols.clamp(SHELL_MIN_COLS, SHELL_MAX_COLS),
                    rows: rows.clamp(SHELL_MIN_ROWS, SHELL_MAX_ROWS),
                })
            }
            Self::Close { shell_id } => {
                if shell_id == 0 {
                    return Err("ShellControl Close requires non-zero shell_id.".into());
                }
                Ok(Self::Close { shell_id })
            }
        }
    }
}

/// Binary shell I/O frame (`0x3C ShellInput` client->host / `0x49 ShellOutput` host->client).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellIoPayload {
    pub shell_id: u32,
    pub data: Vec<u8>,
}

/// Host-to-client ConPTY Remote Shell status & policy event (`0x4A`, max 1 KiB JSON).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ShellEventPayload {
    #[serde(rename_all = "camelCase")]
    Opened {
        shell_id: u32,
        shell_kind: RemoteShellKind,
        shell_label: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cwd: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    Exited {
        shell_id: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        exit_code: Option<i32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    Error { shell_id: u32, message: String },
    #[serde(rename_all = "camelCase")]
    PolicyChanged {
        allowed: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message: Option<String>,
    },
}

impl ShellEventPayload {
    pub fn sanitized(self) -> Self {
        match self {
            Self::Opened {
                shell_id,
                shell_kind,
                shell_label,
                cwd,
            } => Self::Opened {
                shell_id,
                shell_kind,
                shell_label: sanitize_status_text_utf8(Some(shell_label), 64)
                    .unwrap_or_else(|| shell_kind.label().to_string()),
                cwd: sanitize_status_text_utf8(cwd, 320),
            },
            Self::Exited {
                shell_id,
                exit_code,
                reason,
            } => Self::Exited {
                shell_id,
                exit_code,
                reason: sanitize_status_text_utf8(reason, 200),
            },
            Self::Error { shell_id, message } => Self::Error {
                shell_id,
                message: sanitize_status_text_utf8(Some(message), 240)
                    .unwrap_or_else(|| "Remote shell error.".into()),
            },
            Self::PolicyChanged { allowed, message } => Self::PolicyChanged {
                allowed,
                message: sanitize_status_text_utf8(message, 200),
            },
        }
    }
}

/// Kind of quick-place or drive root returned by the Remote File Browser (`0x4B`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RemoteBrowseRootKind {
    Transfers,
    Desktop,
    Downloads,
    Documents,
    Home,
    Drive,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteBrowseRoot {
    pub label: String,
    pub path: String,
    pub kind: RemoteBrowseRootKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteBrowseEntry {
    pub name: String,
    pub is_dir: bool,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub modified_ms: i64,
    #[serde(default)]
    pub readonly: bool,
    #[serde(default)]
    pub is_reparse: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteWalkFileEntry {
    pub relative_path: String,
    pub size: u64,
    #[serde(default)]
    pub modified_ms: i64,
}

/// Operation requested by the client over `0x3D FileBrowserRequest`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum FileBrowserOp {
    ListRoots,
    #[serde(rename_all = "camelCase")]
    ListDir {
        path: String,
    },
    /// Paginated recursive walk of a folder. When `base_dir` is `None`, walks a subfolder inside
    /// `VersyxDesk Transfers` (requires `allow_files` only); when `base_dir` is `Some(_)`, requires
    /// opt-in `allow_file_browser` + Owner scope.
    #[serde(rename_all = "camelCase")]
    WalkFolder {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        base_dir: Option<String>,
        folder_name: String,
        #[serde(default)]
        cursor: u32,
        #[serde(default)]
        max_entries: u16,
    },
    #[serde(rename_all = "camelCase")]
    CreateDir {
        parent_path: String,
        name: String,
    },
    #[serde(rename_all = "camelCase")]
    Rename {
        path: String,
        new_name: String,
    },
    #[serde(rename_all = "camelCase")]
    Delete {
        path: String,
    },
}

/// Client-to-host Remote File Browser & recursive folder walk request (`0x3D`, max 4 KiB JSON).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileBrowserRequestPayload {
    pub request_id: u64,
    #[serde(flatten)]
    pub op: FileBrowserOp,
}

impl FileBrowserRequestPayload {
    pub fn validated(self) -> Result<Self, String> {
        if self.request_id == 0 {
            return Err("FileBrowserRequest requires non-zero request_id.".into());
        }
        let op = match self.op {
            FileBrowserOp::ListRoots => FileBrowserOp::ListRoots,
            FileBrowserOp::ListDir { path } => FileBrowserOp::ListDir {
                path: sanitize_remote_browse_path(&path)?,
            },
            FileBrowserOp::WalkFolder {
                base_dir,
                folder_name,
                cursor,
                max_entries,
            } => {
                let clean_base = match base_dir {
                    None => None,
                    Some(ref s) if s.trim().is_empty() => None,
                    Some(s) => Some(sanitize_remote_browse_path(&s)?),
                };
                let clean_folder = validate_strict_windows_segment(&folder_name)?;
                let capped_entries = if max_entries == 0 {
                    MAX_WALK_FOLDER_PAGE_ENTRIES as u16
                } else {
                    max_entries.min(MAX_WALK_FOLDER_PAGE_ENTRIES as u16)
                };
                FileBrowserOp::WalkFolder {
                    base_dir: clean_base,
                    folder_name: clean_folder,
                    cursor: cursor.min(MAX_WALK_FOLDER_FILES as u32),
                    max_entries: capped_entries,
                }
            }
            FileBrowserOp::CreateDir { parent_path, name } => FileBrowserOp::CreateDir {
                parent_path: sanitize_remote_browse_path(&parent_path)?,
                name: validate_strict_windows_segment(&name)?,
            },
            FileBrowserOp::Rename { path, new_name } => {
                let clean_path = sanitize_remote_browse_path(&path)?;
                if clean_path.len() <= 3 {
                    return Err("Cannot rename a Windows drive root.".into());
                }
                FileBrowserOp::Rename {
                    path: clean_path,
                    new_name: validate_strict_windows_segment(&new_name)?,
                }
            }
            FileBrowserOp::Delete { path } => {
                let clean_path = sanitize_remote_browse_path(&path)?;
                if clean_path.len() <= 3 {
                    return Err("Cannot delete a Windows drive root.".into());
                }
                FileBrowserOp::Delete { path: clean_path }
            }
        };
        Ok(Self {
            request_id: self.request_id,
            op,
        })
    }
}

/// Host-to-client Remote File Browser & folder walk response (`0x4B`, max 128 KiB JSON).
/// Unsolicited policy broadcasts use `request_id: 0`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileBrowserResponsePayload {
    pub request_id: u64,
    pub ok: bool,
    #[serde(default)]
    pub allowed: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub roots: Vec<RemoteBrowseRoot>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_path: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub entries: Vec<RemoteBrowseEntry>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub walk_files: Vec<RemoteWalkFileEntry>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub walk_empty_dirs: Vec<String>,
    /// Starting `WalkFolder` page cursor echoed by host so wire-budget trimming never rewinds `next_cursor`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub walk_cursor: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<u32>,
    #[serde(default)]
    pub total_walk_bytes: u64,
    #[serde(default)]
    pub truncated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl FileBrowserResponsePayload {
    pub fn sanitized(self) -> Self {
        let mut truncated = self.truncated;
        let orig_walk_len = self.walk_files.len().min(MAX_WALK_FOLDER_FILES) as u32;
        let walk_cursor = self
            .walk_cursor
            .map(|c| c.min(MAX_WALK_FOLDER_FILES as u32));
        let next_cursor = self
            .next_cursor
            .map(|c| c.min(MAX_WALK_FOLDER_FILES as u32));
        let start_cursor = walk_cursor.unwrap_or_else(|| {
            next_cursor
                .map(|nc| nc.saturating_sub(orig_walk_len))
                .unwrap_or(0)
        });

        let mut roots = Vec::new();
        if self.roots.len() > 40 {
            truncated = true;
        }
        for r in self.roots.into_iter().take(40) {
            if let Ok(path) = sanitize_remote_browse_path(&r.path) {
                let label = sanitize_status_text_utf8(Some(r.label), 64)
                    .unwrap_or_else(|| path.clone());
                roots.push(RemoteBrowseRoot {
                    label,
                    path,
                    kind: r.kind,
                });
            }
        }

        let mut entries = Vec::new();
        if self.entries.len() > MAX_BROWSE_ENTRIES {
            truncated = true;
        }
        for e in self.entries.into_iter().take(MAX_BROWSE_ENTRIES) {
            // Require strict lossless filename validation so we never display mutated alias names.
            if let Ok(name) = validate_strict_windows_segment(&e.name) {
                entries.push(RemoteBrowseEntry {
                    name,
                    is_dir: e.is_dir,
                    size: e.size,
                    modified_ms: e.modified_ms.max(0),
                    readonly: e.readonly,
                    is_reparse: e.is_reparse,
                });
            }
        }

        let mut walk_files = Vec::new();
        let mut walk_trimmed = self.walk_files.len() > MAX_WALK_FOLDER_PAGE_ENTRIES;
        if walk_trimmed {
            truncated = true;
        }
        for wf in self.walk_files.into_iter().take(MAX_WALK_FOLDER_PAGE_ENTRIES) {
            if wf.size <= MAX_CHUNKED_FILE_BYTES
                && let Ok(segs) = sanitize_native_relative_path(&wf.relative_path)
            {
                walk_files.push(RemoteWalkFileEntry {
                    relative_path: segs.join("/"),
                    size: wf.size,
                    modified_ms: wf.modified_ms.max(0),
                });
            }
        }

        let mut walk_empty_dirs = Vec::new();
        if self.walk_empty_dirs.len() > MAX_WALK_FOLDER_PAGE_ENTRIES {
            truncated = true;
        }
        for dir in self.walk_empty_dirs.into_iter().take(MAX_WALK_FOLDER_PAGE_ENTRIES) {
            if let Ok(segs) = sanitize_native_relative_path(&dir) {
                walk_empty_dirs.push(segs.join("/"));
            }
        }

        // O(N) incremental wire-size budget fitting (`<= MAX_FILE_BROWSER_RESPONSE_BYTES`) so large
        // directory listings or long multi-byte filenames never trigger O(N^2) re-serialization
        // or skip/rewind paginated `WalkFolder` cursors!
        let mut out = Self {
            request_id: self.request_id,
            ok: self.ok,
            allowed: self.allowed,
            roots: Vec::new(),
            current_path: self
                .current_path
                .and_then(|p| sanitize_remote_browse_path(&p).ok()),
            parent_path: self
                .parent_path
                .and_then(|p| sanitize_remote_browse_path(&p).ok()),
            entries: Vec::new(),
            walk_files: Vec::new(),
            walk_empty_dirs: Vec::new(),
            walk_cursor,
            next_cursor,
            total_walk_bytes: self.total_walk_bytes.min(MAX_WALK_FOLDER_TOTAL_BYTES),
            truncated,
            message: sanitize_status_text_utf8(self.message, 200),
            error: sanitize_status_text_utf8(self.error, 240),
        };

        // Reserve conservative overhead for JSON field keys/brackets/commas (`"roots":[],` etc.).
        let base_bytes = serde_json::to_vec(&out)
            .map(|b| b.len())
            .unwrap_or(MAX_FILE_BROWSER_RESPONSE_BYTES);
        let budget = MAX_FILE_BROWSER_RESPONSE_BYTES.saturating_sub(base_bytes.saturating_add(160));
        let mut used = 0usize;

        for r in roots {
            let item_len = serde_json::to_vec(&r).map(|b| b.len() + 1).unwrap_or(usize::MAX);
            if used.saturating_add(item_len) <= budget {
                used += item_len;
                out.roots.push(r);
            } else {
                out.truncated = true;
                break;
            }
        }
        for e in entries {
            let item_len = serde_json::to_vec(&e).map(|b| b.len() + 1).unwrap_or(usize::MAX);
            if used.saturating_add(item_len) <= budget {
                used += item_len;
                out.entries.push(e);
            } else {
                out.truncated = true;
                break;
            }
        }
        for wf in walk_files {
            let item_len = serde_json::to_vec(&wf).map(|b| b.len() + 1).unwrap_or(usize::MAX);
            if used.saturating_add(item_len) <= budget {
                used += item_len;
                out.walk_files.push(wf);
            } else {
                walk_trimmed = true;
                out.truncated = true;
                break;
            }
        }
        for dir in walk_empty_dirs {
            let item_len = serde_json::to_vec(&dir).map(|b| b.len() + 1).unwrap_or(usize::MAX);
            if used.saturating_add(item_len) <= budget {
                used += item_len;
                out.walk_empty_dirs.push(dir);
            } else {
                out.truncated = true;
                break;
            }
        }

        if walk_trimmed {
            out.next_cursor = Some(
                start_cursor
                    .saturating_add(out.walk_files.len() as u32)
                    .min(MAX_WALK_FOLDER_FILES as u32),
            );
        }

        // Final constant-time safety check with `next_cursor` already populated so the 128 KiB cap
        // is self-evidently airtight.
        while serde_json::to_vec(&out)
            .map(|b| b.len() > MAX_FILE_BROWSER_RESPONSE_BYTES)
            .unwrap_or(true)
        {
            if out.walk_empty_dirs.pop().is_some() || out.entries.pop().is_some() {
                out.truncated = true;
            } else if out.walk_files.pop().is_some() {
                out.truncated = true;
                out.next_cursor = Some(
                    start_cursor
                        .saturating_add(out.walk_files.len() as u32)
                        .min(MAX_WALK_FOLDER_FILES as u32),
                );
            } else if out.roots.pop().is_some() {
                out.truncated = true;
            } else {
                break;
            }
        }
        out
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileTransferCancelPayload {
    pub transfer_id: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

impl FileTransferCancelPayload {
    pub fn sanitized(self) -> Self {
        Self {
            transfer_id: self.transfer_id,
            reason: sanitize_update_text(self.reason, 160),
        }
    }
}

/// Safe human-initiated remote workstation power actions (`0x31`/`0x40`).
/// Strictly excluded from MCP tools and autonomous AI Co-Pilot runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PowerActionKind {
    Lock,
    Sleep,
    Restart,
}

impl PowerActionKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Lock => "Lock",
            Self::Sleep => "Sleep",
            Self::Restart => "Restart",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PowerActionRequestPayload {
    pub request_id: u64,
    pub action: PowerActionKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PowerActionErrorCode {
    PolicyDisabled,
    Busy,
    OsFailed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PowerActionResultPayload {
    pub request_id: u64,
    pub action: PowerActionKind,
    pub ok: bool,
    #[serde(default)]
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<PowerActionErrorCode>,
    /// Optional live policy broadcast (`request_id: 0`) when the host toggles
    /// `Remote power actions` in Host Card Settings mid-session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub power_actions_allowed: Option<bool>,
}

impl PowerActionResultPayload {
    pub fn sanitized(self) -> Self {
        Self {
            request_id: self.request_id,
            action: self.action,
            ok: self.ok,
            message: sanitize_update_text(Some(self.message), 200).unwrap_or_default(),
            error: sanitize_update_text(self.error, 240),
            code: self.code,
            power_actions_allowed: self.power_actions_allowed,
        }
    }
}

fn default_true_bool() -> bool {
    true
}

/// Discrete supported display mode on a Windows monitor (`0x42 DisplayModeResponse`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DisplayModeEntry {
    pub width: u32,
    pub height: u32,
    pub refresh_hz: u32,
}

impl DisplayModeEntry {
    pub fn is_valid(self) -> bool {
        (DISPLAY_MODE_MIN_WIDTH..=DISPLAY_MODE_MAX_WIDTH).contains(&self.width)
            && (DISPLAY_MODE_MIN_HEIGHT..=DISPLAY_MODE_MAX_HEIGHT).contains(&self.height)
            && (24..=360).contains(&self.refresh_hz)
    }
}

/// Post-auth Windows physical vs. Virtual Display Driver (VDD / Indirect Display Driver) status.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HeadlessDisplayStatus {
    #[serde(default)]
    pub has_physical_monitor: bool,
    #[serde(default)]
    pub vdd_detected: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vdd_name: Option<String>,
    #[serde(default)]
    pub virtual_monitor_active: bool,
}

impl HeadlessDisplayStatus {
    pub fn sanitized(self) -> Self {
        Self {
            has_physical_monitor: self.has_physical_monitor,
            vdd_detected: self.vdd_detected,
            vdd_name: sanitize_update_text(self.vdd_name, 96),
            virtual_monitor_active: self.virtual_monitor_active,
        }
    }
}

/// Human-initiated dynamic display mode & DPI operations (`0x32`).
/// Strictly excluded from MCP tools and autonomous AI Co-Pilot runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum DisplayModeOp {
    QueryModes {
        #[serde(default)]
        monitor_index: u32,
    },
    ApplyMode {
        #[serde(default)]
        monitor_index: u32,
        width: u32,
        height: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        refresh_hz: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        dpi_scale_pct: Option<u32>,
        #[serde(default = "default_true_bool")]
        auto_restore_on_disconnect: bool,
    },
    ConfirmMode {
        #[serde(default)]
        monitor_index: u32,
    },
    RevertPending {
        #[serde(default)]
        monitor_index: u32,
    },
    RestoreOriginal {
        #[serde(default)]
        monitor_index: u32,
    },
}

impl DisplayModeOp {
    pub fn monitor_index(&self) -> u32 {
        match *self {
            Self::QueryModes { monitor_index }
            | Self::ApplyMode { monitor_index, .. }
            | Self::ConfirmMode { monitor_index }
            | Self::RevertPending { monitor_index }
            | Self::RestoreOriginal { monitor_index } => monitor_index,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DisplayModeRequestPayload {
    pub request_id: u64,
    #[serde(flatten)]
    pub op: DisplayModeOp,
}

impl DisplayModeRequestPayload {
    pub fn validated(self) -> Result<Self, String> {
        if self.op.monitor_index() > 31 {
            return Err(format!(
                "Display monitor index {} out of range (max 31).",
                self.op.monitor_index()
            ));
        }
        if let DisplayModeOp::ApplyMode {
            width,
            height,
            refresh_hz,
            dpi_scale_pct,
            ..
        } = self.op
        {
            if !(DISPLAY_MODE_MIN_WIDTH..=DISPLAY_MODE_MAX_WIDTH).contains(&width)
                || !(DISPLAY_MODE_MIN_HEIGHT..=DISPLAY_MODE_MAX_HEIGHT).contains(&height)
            {
                return Err(format!(
                    "Requested resolution {width}×{height} is outside safe bounds ({DISPLAY_MODE_MIN_WIDTH}×{DISPLAY_MODE_MIN_HEIGHT}..={DISPLAY_MODE_MAX_WIDTH}×{DISPLAY_MODE_MAX_HEIGHT})."
                ));
            }
            if let Some(hz) = refresh_hz
                && !(24..=360).contains(&hz)
            {
                return Err(format!(
                    "Requested refresh rate {hz} Hz is outside safe bounds (24..=360 Hz)."
                ));
            }
            if let Some(dpi) = dpi_scale_pct
                && !SUPPORTED_DPI_SCALE_PRESETS.contains(&dpi)
            {
                return Err(format!(
                    "Unsupported DPI scale {dpi}% (supported: 100%, 125%, 150%, 175%, 200%)."
                ));
            }
        }
        Ok(self)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DisplayModeErrorCode {
    PolicyDisabled,
    UnsupportedMode,
    MonitorNotFound,
    Busy,
    NoOriginalMode,
    OsFailed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DisplayModeResponsePayload {
    /// Matches `DisplayModeRequestPayload::request_id`, or `0` for unsolicited host notices
    /// (e.g. automatic 15-second rollback timeout or restore event).
    #[serde(default)]
    pub request_id: u64,
    pub ok: bool,
    #[serde(default)]
    pub monitor_index: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_mode: Option<DisplayModeEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_dpi_scale_pct: Option<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub supported_modes: Vec<DisplayModeEntry>,
    #[serde(default)]
    pub modified: bool,
    #[serde(default)]
    pub awaiting_confirm: bool,
    #[serde(default)]
    pub confirm_timeout_secs: u32,
    /// Optional authoritative live policy state (`allowDisplayResize`) from the host so client UI
    /// updates immediately if the owner toggles Host Card Settings mid-session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resize_allowed: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub headless_status: Option<HeadlessDisplayStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<DisplayModeErrorCode>,
}

impl DisplayModeResponsePayload {
    pub fn sanitized(self) -> Self {
        let supported_modes: Vec<DisplayModeEntry> = self
            .supported_modes
            .into_iter()
            .filter(|m| m.is_valid())
            .take(MAX_DISPLAY_MODES_PER_RESPONSE)
            .collect();
        let current_mode = self.current_mode.filter(|m| m.is_valid());
        let current_dpi_scale_pct = self
            .current_dpi_scale_pct
            .filter(|d| (50..=500).contains(d));
        Self {
            request_id: self.request_id,
            ok: self.ok,
            monitor_index: self.monitor_index.min(31),
            current_mode,
            current_dpi_scale_pct,
            supported_modes,
            modified: self.modified,
            awaiting_confirm: self.awaiting_confirm,
            confirm_timeout_secs: self.confirm_timeout_secs.min(60),
            resize_allowed: self.resize_allowed,
            headless_status: self.headless_status.map(HeadlessDisplayStatus::sanitized),
            message: sanitize_update_text(self.message, 200),
            error: sanitize_update_text(self.error, 240),
            code: self.code,
        }
    }
}

/// Picks the closest supported discrete display mode for a desired client viewport target
/// `(target_w, target_h)`, minimizing relative dimension error + aspect ratio deviation and
/// preferring higher refresh rate & higher pixel count on ties.
pub fn pick_closest_display_mode(
    modes: &[DisplayModeEntry],
    target_w: u32,
    target_h: u32,
) -> Option<DisplayModeEntry> {
    let tw = target_w.clamp(DISPLAY_MODE_MIN_WIDTH, DISPLAY_MODE_MAX_WIDTH) as f64;
    let th = target_h.clamp(DISPLAY_MODE_MIN_HEIGHT, DISPLAY_MODE_MAX_HEIGHT) as f64;
    let target_aspect = tw / th;

    modes
        .iter()
        .copied()
        .filter(|m| m.is_valid())
        .min_by(|a, b| {
            let score = |m: DisplayModeEntry| -> u64 {
                let w = m.width as f64;
                let h = m.height as f64;
                let dim_err = ((w - tw).abs() / tw) + ((h - th).abs() / th);
                let aspect_err = ((w / h) - target_aspect).abs();
                let combined = (dim_err + 0.35 * aspect_err).max(0.0);
                (combined * 1_000_000.0).round().min(u64::MAX as f64) as u64
            };
            score(*a)
                .cmp(&score(*b))
                .then_with(|| b.refresh_hz.cmp(&a.refresh_hz))
                .then_with(|| {
                    (u64::from(b.width) * u64::from(b.height))
                        .cmp(&(u64::from(a.width) * u64::from(a.height)))
                })
        })
}

/// Post-HMAC Attended "Knock to Connect" pending approval notice (`0x41`).
/// Strictly carries ZERO host metadata (no host name, monitors, resolutions, or MAC) until the
/// host owner clicks Approve and `0x03 AuthResult { ok: true, ... }` is transmitted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthPendingPayload {
    pub timeout_secs: u32,
    #[serde(default)]
    pub pending_id: u64,
}

impl AuthPendingPayload {
    pub fn sanitized(self) -> Self {
        Self {
            timeout_secs: self.timeout_secs.clamp(5, 120),
            pending_id: self.pending_id,
        }
    }
}

/// Human-only Privacy Curtain toggle request (`0x33`).
/// Strictly excluded from MCP tools and autonomous AI Co-Pilot runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrivacyCurtainRequestPayload {
    pub enabled: bool,
    /// When true, also suppresses physical non-injected local mouse & keyboard input while
    /// permitting remote injected `SendInput` (Ctrl+Alt+Del and Ctrl+Alt+Esc always escape).
    #[serde(default)]
    pub lock_local_input: bool,
}

/// Authoritative host Privacy Curtain status update (`0x43`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrivacyCurtainStatusPayload {
    pub active: bool,
    #[serde(default)]
    pub local_input_locked: bool,
    #[serde(default)]
    pub allowed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl PrivacyCurtainStatusPayload {
    pub fn sanitized(self) -> Self {
        Self {
            active: self.active,
            local_input_locked: self.active && self.local_input_locked,
            allowed: self.allowed,
            message: sanitize_update_text(self.message, 200),
            error: sanitize_update_text(self.error, 240),
        }
    }
}

/// Requested video transport mode sent by client (`0x34 VideoCodecConfig`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VideoCodecMode {
    #[default]
    Auto,
    Tiles,
    H264,
    Hevc,
}

/// Currently active video transport codec reported by host (`0x45 VideoCodecStatus`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActiveVideoCodec {
    #[default]
    Tiles,
    H264,
    Hevc,
}

impl ActiveVideoCodec {
    pub fn wire_id(self) -> u8 {
        match self {
            Self::Tiles => 0,
            Self::H264 => 1,
            Self::Hevc => 2,
        }
    }

    pub fn from_video_wire_id(v: u8) -> Option<Self> {
        match v {
            1 => Some(Self::H264),
            2 => Some(Self::Hevc),
            _ => None,
        }
    }

    pub fn to_video_wire_id(self) -> Option<u8> {
        match self {
            Self::H264 => Some(1),
            Self::Hevc => Some(2),
            Self::Tiles => None,
        }
    }

    pub fn badge_label(self, hardware_accelerated: bool) -> &'static str {
        match (self, hardware_accelerated) {
            (Self::Hevc, true) => "HEVC HW",
            (Self::Hevc, false) => "HEVC",
            (Self::H264, true) => "H.264 HW",
            (Self::H264, false) => "H.264",
            (Self::Tiles, _) => "LZ4",
        }
    }
}

fn default_lossless_text_refinement() -> bool {
    true
}

fn is_zero_u32(v: &u32) -> bool {
    *v == 0
}

fn is_false_bool(v: &bool) -> bool {
    !*v
}

/// Client-to-host video codec preference, bitrate bounds, and cellular profile (`0x34`).
/// Desktop callers leaving the optional cellular fields at `0` / `false` serialize byte-for-byte
/// identically to legacy `v0.1.17+` payloads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoCodecConfigPayload {
    #[serde(default)]
    pub mode: VideoCodecMode,
    /// Bitrate ceiling in kbps (`0` = Auto [15 Mbps desktop / 4 Mbps cellular]; otherwise clamped
    /// to `1,500..=50,000` on desktop or `300..=50,000` when cellular/low-bandwidth is active).
    #[serde(default)]
    pub max_bitrate_kbps: u32,
    /// When true, emits a 100% lossless LZ4 RGB444 refresh after motion stops so text
    /// stays razor-sharp with zero YUV 4:2:0 chroma subsampling blur.
    #[serde(default = "default_lossless_text_refinement")]
    pub lossless_text_refinement: bool,
    /// Preferred HDR-to-SDR tone-mapping operator when streaming a Windows 11 HDR monitor.
    #[serde(default)]
    pub hdr_tone_map: HdrToneMapOperator,
    /// Optional ABR floor in kbps (`0` = profile default: `1,500` desktop / `300` cellular;
    /// explicit clamped to `300..=effective_max_bitrate_kbps`).
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub min_bitrate_kbps: u32,
    /// Optional capture/encode FPS ceiling (`0` = host default; explicit clamped `10..=120`).
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub max_fps: u32,
    /// Optional GOP / keyframe interval in seconds (`0` = profile default: `2 s` desktop / `4 s` cellular;
    /// explicit clamped `2..=10`).
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub keyframe_interval_secs: u32,
    /// Enables cellular-friendly ABR defaults (`300 kbps` floor, `4,000 kbps` Auto ceiling,
    /// fine `100 kbps` steps below `1.5 Mbps`, hysteresis FPS scaling, `4 s` GOP).
    #[serde(default, skip_serializing_if = "is_false_bool")]
    pub low_bandwidth_profile: bool,
}

impl Default for VideoCodecConfigPayload {
    fn default() -> Self {
        Self {
            mode: VideoCodecMode::Auto,
            max_bitrate_kbps: 0,
            lossless_text_refinement: true,
            hdr_tone_map: HdrToneMapOperator::default(),
            min_bitrate_kbps: 0,
            max_fps: 0,
            keyframe_interval_secs: 0,
            low_bandwidth_profile: false,
        }
    }
}

impl VideoCodecConfigPayload {
    pub fn sanitized(self) -> Self {
        let cellular_floor_enabled = self.low_bandwidth_profile
            || (self.min_bitrate_kbps > 0 && self.min_bitrate_kbps < VIDEO_MIN_BITRATE_KBPS);
        let max_floor = if cellular_floor_enabled {
            VIDEO_CELLULAR_MIN_BITRATE_KBPS
        } else {
            VIDEO_MIN_BITRATE_KBPS
        };
        let max_bitrate_kbps = if self.max_bitrate_kbps == 0 {
            0
        } else {
            self.max_bitrate_kbps.clamp(max_floor, VIDEO_MAX_BITRATE_KBPS)
        };
        let eff_max = if max_bitrate_kbps == 0 {
            if self.low_bandwidth_profile {
                VIDEO_CELLULAR_DEFAULT_MAX_BITRATE_KBPS
            } else {
                VIDEO_DEFAULT_AUTO_MAX_BITRATE_KBPS
            }
        } else {
            max_bitrate_kbps
        };
        let min_bitrate_kbps = if self.min_bitrate_kbps == 0 {
            0
        } else {
            self.min_bitrate_kbps
                .clamp(VIDEO_CELLULAR_MIN_BITRATE_KBPS, eff_max)
        };
        let max_fps = if self.max_fps == 0 {
            0
        } else {
            self.max_fps.clamp(VIDEO_MIN_FPS_CAP, VIDEO_MAX_FPS_CAP)
        };
        let keyframe_interval_secs = if self.keyframe_interval_secs == 0 {
            0
        } else {
            self.keyframe_interval_secs
                .clamp(VIDEO_MIN_KEYFRAME_INTERVAL_SECS, VIDEO_MAX_KEYFRAME_INTERVAL_SECS)
        };
        Self {
            mode: self.mode,
            max_bitrate_kbps,
            lossless_text_refinement: self.lossless_text_refinement,
            hdr_tone_map: self.hdr_tone_map,
            min_bitrate_kbps,
            max_fps,
            keyframe_interval_secs,
            low_bandwidth_profile: self.low_bandwidth_profile,
        }
    }

    pub fn effective_max_bitrate_kbps(self) -> u32 {
        let clean = self.sanitized();
        if clean.max_bitrate_kbps == 0 {
            if clean.low_bandwidth_profile {
                VIDEO_CELLULAR_DEFAULT_MAX_BITRATE_KBPS
            } else {
                VIDEO_DEFAULT_AUTO_MAX_BITRATE_KBPS
            }
        } else {
            clean.max_bitrate_kbps
        }
    }

    pub fn effective_min_bitrate_kbps(self) -> u32 {
        let clean = self.sanitized();
        let eff_max = clean.effective_max_bitrate_kbps();
        if clean.min_bitrate_kbps > 0 {
            clean
                .min_bitrate_kbps
                .clamp(VIDEO_CELLULAR_MIN_BITRATE_KBPS, eff_max)
        } else if clean.low_bandwidth_profile {
            VIDEO_CELLULAR_MIN_BITRATE_KBPS.min(eff_max)
        } else {
            VIDEO_MIN_BITRATE_KBPS.min(eff_max)
        }
    }

    pub fn effective_keyframe_interval_secs(self) -> u32 {
        let clean = self.sanitized();
        if clean.keyframe_interval_secs > 0 {
            clean.keyframe_interval_secs
        } else if clean.low_bandwidth_profile {
            4
        } else {
            VIDEO_DEFAULT_KEYFRAME_INTERVAL_SECS
        }
    }
}

/// Host-to-client authoritative video codec status & telemetry (`0x45`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoCodecStatusPayload {
    #[serde(default)]
    pub active_codec: ActiveVideoCodec,
    #[serde(default)]
    pub hardware_accelerated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encoder_name: Option<String>,
    #[serde(default)]
    pub target_bitrate_kbps: u32,
    #[serde(default = "default_lossless_text_refinement")]
    pub lossless_text_refinement: bool,
    #[serde(default)]
    pub h264_supported: bool,
    #[serde(default)]
    pub hevc_supported: bool,
    #[serde(default)]
    pub hdr_active: bool,
    #[serde(default)]
    pub hdr_tone_map: HdrToneMapOperator,
    /// True when the active hardware video encoder is consuming DXGI VRAM surfaces directly via
    /// `IMFDXGIDeviceManager` + D3D11 Video Processor (`BGRA -> NV12`) with zero CPU staging readback.
    #[serde(default)]
    pub zero_copy_gpu: bool,
    /// Number of displays currently streaming H.264 / HEVC video (`0` in Tiles mode, `1..=4` when active).
    #[serde(default)]
    pub active_video_monitors: u32,
    /// Active ABR minimum floor in kbps (`0` omitted when legacy/Tiles).
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub min_bitrate_kbps: u32,
    /// Active capture/encode FPS target (`0` omitted when host default/Tiles).
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub effective_fps: u32,
    /// True when the host session is running the cellular low-bandwidth ABR profile.
    #[serde(default, skip_serializing_if = "is_false_bool")]
    pub low_bandwidth_profile: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

impl VideoCodecStatusPayload {
    pub fn sanitized(self) -> Self {
        let hw_accel = self.hardware_accelerated && self.active_codec != ActiveVideoCodec::Tiles;
        let is_tiles = self.active_codec == ActiveVideoCodec::Tiles;
        let mut out = Self {
            active_codec: self.active_codec,
            hardware_accelerated: hw_accel,
            encoder_name: sanitize_update_text(self.encoder_name, 80),
            target_bitrate_kbps: self.target_bitrate_kbps.min(VIDEO_MAX_BITRATE_KBPS),
            lossless_text_refinement: self.lossless_text_refinement,
            h264_supported: self.h264_supported,
            hevc_supported: self.hevc_supported,
            hdr_active: self.hdr_active,
            hdr_tone_map: self.hdr_tone_map,
            zero_copy_gpu: self.zero_copy_gpu && hw_accel,
            active_video_monitors: if is_tiles {
                0
            } else {
                self.active_video_monitors
                    .min(MAX_SUBSCRIBED_MONITORS as u32)
            },
            min_bitrate_kbps: if is_tiles {
                0
            } else {
                self.min_bitrate_kbps.min(VIDEO_MAX_BITRATE_KBPS)
            },
            effective_fps: if is_tiles {
                0
            } else {
                self.effective_fps.min(VIDEO_MAX_FPS_CAP)
            },
            low_bandwidth_profile: self.low_bandwidth_profile,
            message: sanitize_update_text(self.message, 200),
        };
        // Enforce strict backward-compatible `MAX_VIDEO_CODEC_STATUS_BYTES` (512 B) wire ceiling
        // even with multi-byte UTF-8 GPU MFT friendly names + status messages so `write_native_message`
        // can never disconnect a live session or violate legacy `<= v0.1.25` peer limits.
        while serde_json::to_vec(&out)
            .map(|v| v.len())
            .unwrap_or(usize::MAX)
            > MAX_VIDEO_CODEC_STATUS_BYTES
        {
            if let Some(ref mut msg) = out.message {
                if msg.pop().is_some() {
                    if msg.is_empty() {
                        out.message = None;
                    }
                    continue;
                }
                out.message = None;
            } else if let Some(ref mut name) = out.encoder_name {
                if name.pop().is_some() {
                    if name.is_empty() {
                        out.encoder_name = None;
                    }
                    continue;
                }
                out.encoder_name = None;
            } else {
                break;
            }
        }
        out
    }
}

/// Binary H.264 / HEVC Annex-B access unit delivered over `0x44 VideoFrame`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeVideoFrame {
    pub seq: u64,
    pub monitor_index: u32,
    pub width: u32,
    pub height: u32,
    pub codec: ActiveVideoCodec,
    pub is_keyframe: bool,
    pub bitrate_kbps: u32,
    pub data: Vec<u8>,
}

const VIDEO_FRAME_HEADER_BYTES: usize = 26;
const VIDEO_FRAME_FLAG_KEYFRAME: u8 = 0x01;

#[derive(Debug, Clone)]
pub enum NativeMessage {
    ServerHello(ServerHelloPayload),
    ClientAuth(ClientAuthPayload),
    AuthPending(AuthPendingPayload),
    AuthResult(AuthResultPayload),
    FrameUpdate(NativeFrameUpdate),
    MonitorsChanged(MonitorsChangedPayload),
    ClipboardUpdate(String),
    FileTransferAck(FileTransferAckPayload),
    Pong(u64),
    AudioFrame(NativeAudioFrame),
    AudioStatus(AudioStatusPayload),
    ClipboardImageUpdate(NativeClipboardImage),
    HostTelemetry(HostTelemetryPayload),
    DisconnectNotice(DisconnectNoticePayload),
    UiTreeResponse(UiTreeResponsePayload),
    HostUpdateStatus(HostUpdateStatusPayload),
    CursorShapeUpdate(NativeCursorShapeUpdate),
    FileListResponse(FileListResponsePayload),
    FileChunkData(FileChunkPayload),
    FileTransferEvent(FileTransferEventPayload),
    PowerActionResult(PowerActionResultPayload),
    DisplayModeResponse(DisplayModeResponsePayload),
    PrivacyCurtainStatus(PrivacyCurtainStatusPayload),
    VideoFrame(NativeVideoFrame),
    VideoCodecStatus(VideoCodecStatusPayload),
    WindowControlResponse(WindowControlResponsePayload),
    AnnotationStatus(AnnotationStatusPayload),
    SupportChatEvent(SupportChatEventPayload),
    ShellOutput(ShellIoPayload),
    ShellEvent(ShellEventPayload),
    FileBrowserResponse(FileBrowserResponsePayload),
    GamepadStatus(GamepadStatusPayload),
    MouseEvent {
        x: i32,
        y: i32,
        button_mask: u8,
        wheel_delta_y: i16,
        wheel_delta_x: i16,
    },
    KeyEvent {
        keysym: u32,
        pressed: bool,
    },
    ClipboardSet(String),
    SelectMonitor(u32),
    RequestKeyframe,
    FileUpload {
        filename: String,
        data: Vec<u8>,
    },
    Ping(u64),
    SetAudio(bool),
    ClipboardImageSet(NativeClipboardImage),
    UiTreeRequest(UiTreeRequestPayload),
    HostUpdateRequest(HostUpdateRequestPayload),
    SubscribeMonitors(SubscribeMonitorsPayload),
    MonitorMouseEvent {
        monitor_index: u32,
        x: i32,
        y: i32,
        button_mask: u8,
        wheel_delta_y: i16,
        wheel_delta_x: i16,
    },
    FileListRequest(FileListRequestPayload),
    FileTransferBegin(FileTransferBeginPayload),
    FileChunkUpload(FileChunkPayload),
    FileTransferCancel(FileTransferCancelPayload),
    PowerActionRequest(PowerActionRequestPayload),
    DisplayModeRequest(DisplayModeRequestPayload),
    PrivacyCurtainRequest(PrivacyCurtainRequestPayload),
    VideoCodecConfig(VideoCodecConfigPayload),
    WindowControlRequest(WindowControlRequestPayload),
    RelativeMouseEvent {
        dx: i32,
        dy: i32,
        button_mask: u8,
        wheel_delta_y: i16,
        wheel_delta_x: i16,
    },
    PenEvent(NativePenEvent),
    PinchGestureEvent(NativePinchGestureEvent),
    AnnotationEvent(AnnotationEventPayload),
    SupportChatMessage(SupportChatMessagePayload),
    ShellControl(ShellControlPayload),
    ShellInput(ShellIoPayload),
    FileBrowserRequest(FileBrowserRequestPayload),
    GamepadEvent(GamepadEventPayload),
    TouchEvent(TouchEventPayload),
}

/// Computes raw 32-byte SHA-256 digest of a DER-encoded TLS certificate for channel binding.
pub fn cert_sha256_bytes(der: &[u8]) -> [u8; 32] {
    let digest = Sha256::digest(der);
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    out
}

/// Computes `HMAC-SHA256(secret, "VDXP-AUTH-V1" || nonce)` (legacy helper; rejects empty secrets on verify).
pub fn compute_auth_hmac(secret: &str, nonce: &[u8; 32]) -> [u8; 32] {
    let mut mac =
        HmacSha256::new_from_slice(secret.as_bytes()).expect("HMAC accepts any key length");
    mac.update(b"VDXP-AUTH-V1");
    mac.update(nonce);
    let result = mac.finalize().into_bytes();
    let mut out = [0u8; 32];
    out.copy_from_slice(&result);
    out
}

/// Constant-time verification of the V1 HMAC-SHA256 auth proof (always rejects empty/whitespace secrets).
pub fn verify_auth_hmac(secret: &str, nonce: &[u8; 32], candidate: &[u8; 32]) -> bool {
    if secret.trim().is_empty() {
        return false;
    }
    let expected = compute_auth_hmac(secret, nonce);
    bool::from(expected.ct_eq(candidate))
}

/// Channel-bound V2 client auth proof bound to the exact peer TLS server certificate SHA-256 + both nonces.
/// Defeats active TLS MITM relay attacks even with zero manual fingerprint configuration.
pub fn compute_client_auth_hmac(
    secret: &str,
    cert_sha256: &[u8; 32],
    server_nonce: &[u8; 32],
    client_nonce: &[u8; 32],
) -> [u8; 32] {
    let mut mac =
        HmacSha256::new_from_slice(secret.as_bytes()).expect("HMAC accepts any key length");
    mac.update(b"VDXP-AUTH-V2");
    mac.update(cert_sha256);
    mac.update(server_nonce);
    mac.update(client_nonce);
    let result = mac.finalize().into_bytes();
    let mut out = [0u8; 32];
    out.copy_from_slice(&result);
    out
}

/// Constant-time verification of the channel-bound V2 client proof (rejects empty/whitespace secrets).
pub fn verify_client_auth_hmac(
    secret: &str,
    cert_sha256: &[u8; 32],
    server_nonce: &[u8; 32],
    client_nonce: &[u8; 32],
    candidate: &[u8; 32],
) -> bool {
    if secret.trim().is_empty() {
        return false;
    }
    let expected = compute_client_auth_hmac(secret, cert_sha256, server_nonce, client_nonce);
    bool::from(expected.ct_eq(candidate))
}

/// Mutual-auth V2 server proof returned inside `AuthResultPayload::server_hmac` so a rogue/MITM host
/// cannot impersonate a trusted PC without possessing the shared Access Token.
pub fn compute_server_auth_hmac(
    secret: &str,
    cert_sha256: &[u8; 32],
    server_nonce: &[u8; 32],
    client_nonce: &[u8; 32],
) -> [u8; 32] {
    let mut mac =
        HmacSha256::new_from_slice(secret.as_bytes()).expect("HMAC accepts any key length");
    mac.update(b"VDXP-SERVER-V2");
    mac.update(cert_sha256);
    mac.update(server_nonce);
    mac.update(client_nonce);
    let result = mac.finalize().into_bytes();
    let mut out = [0u8; 32];
    out.copy_from_slice(&result);
    out
}

/// Incremental SHA-256 helper shared by client and host streaming file transfers so both sides
/// compute identical lowercase hex digests without duplicating hashing dependencies.
pub struct IncrementalSha256 {
    hasher: Sha256,
}

impl Default for IncrementalSha256 {
    fn default() -> Self {
        Self::new()
    }
}

impl IncrementalSha256 {
    pub fn new() -> Self {
        Self {
            hasher: Sha256::new(),
        }
    }

    pub fn update(&mut self, bytes: &[u8]) {
        self.hasher.update(bytes);
    }

    pub fn finalize_hex(self) -> String {
        let digest = self.hasher.finalize();
        let mut out = String::with_capacity(64);
        for b in digest {
            use std::fmt::Write as _;
            let _ = write!(&mut out, "{b:02x}");
        }
        out
    }

    /// Computes the current lowercase 64-hex SHA-256 digest without consuming the running state,
    /// allowing resumable chunked sync to verify a prefix digest and continue hashing the tail.
    pub fn clone_finalize_hex(&self) -> String {
        let digest = self.hasher.clone().finalize();
        let mut out = String::with_capacity(64);
        for b in digest {
            use std::fmt::Write as _;
            let _ = write!(&mut out, "{b:02x}");
        }
        out
    }
}

/// Constant-time comparison of two lowercase hex digests (returns `false` on length mismatch).
pub fn constant_time_hex_eq(a: &str, b: &str) -> bool {
    a.len() == b.len() && bool::from(a.as_bytes().ct_eq(b.as_bytes()))
}

/// Constant-time client-side verification of the host's mutual-auth `server_hmac`.
pub fn verify_server_auth_hmac(
    secret: &str,
    cert_sha256: &[u8; 32],
    server_nonce: &[u8; 32],
    client_nonce: &[u8; 32],
    candidate: &[u8; 32],
) -> bool {
    if secret.trim().is_empty() {
        return false;
    }
    let expected = compute_server_auth_hmac(secret, cert_sha256, server_nonce, client_nonce);
    bool::from(expected.ct_eq(candidate))
}

/// Computes a human-readable colon-separated SHA-256 fingerprint for a DER certificate.
pub fn cert_sha256_fingerprint(der: &[u8]) -> String {
    let digest = Sha256::digest(der);
    digest
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(":")
}

/// Generates or reloads a persistent self-signed ECDSA TLS certificate for `versyxdesk-host`.
/// Applies owner-only NTFS/POSIX permissions to `cert_dir` and `host-key.der`.
pub fn load_or_generate_host_cert(cert_dir: &Path) -> Result<(Vec<u8>, Vec<u8>, String), String> {
    use chrono::{Datelike, Duration as ChronoDuration, Utc};
    use rcgen::{CertificateParams, DistinguishedName, DnType, ExtendedKeyUsagePurpose, KeyPair};

    let cert_path = cert_dir.join("host-cert.der");
    let key_path = cert_dir.join("host-key.der");
    if cert_path.is_file()
        && key_path.is_file()
        && let (Ok(cert_der), Ok(key_der)) = (std::fs::read(&cert_path), std::fs::read(&key_path))
        && !cert_der.is_empty()
        && !key_der.is_empty()
    {
        let _ = crate::store::config::restrict_path_to_owner(cert_dir);
        let _ = crate::store::config::restrict_path_to_owner(&key_path);
        let fp = cert_sha256_fingerprint(&cert_der);
        return Ok((cert_der, key_der, fp));
    }

    std::fs::create_dir_all(cert_dir)
        .map_err(|e| format!("Failed creating host cert directory: {e}"))?;
    let _ = crate::store::config::restrict_path_to_owner(cert_dir);

    let mut params = CertificateParams::new(vec![
        "versyxdesk.local".to_string(),
        "localhost".to_string(),
    ])
    .map_err(|e| format!("Failed building TLS certificate params: {e}"))?;
    let mut dn = DistinguishedName::new();
    dn.push(DnType::CommonName, "VersyxDesk Native Host");
    dn.push(DnType::OrganizationName, "Versyx Digital");
    params.distinguished_name = dn;
    params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];

    let start = Utc::now() - ChronoDuration::days(1);
    let end = Utc::now() + ChronoDuration::days(3650);
    params.not_before = rcgen::date_time_ymd(start.year(), start.month() as u8, start.day() as u8);
    params.not_after = rcgen::date_time_ymd(end.year(), end.month() as u8, end.day() as u8);

    let key_pair =
        KeyPair::generate().map_err(|e| format!("Failed generating host ECDSA key pair: {e}"))?;
    let cert = params
        .self_signed(&key_pair)
        .map_err(|e| format!("Failed self-signing host TLS certificate: {e}"))?;

    let cert_der = cert.der().to_vec();
    let key_der = key_pair.serialize_der();

    let cert_tmp = cert_dir.join(format!("host-cert.der.tmp.{}", uuid::Uuid::new_v4()));
    let key_tmp = cert_dir.join(format!("host-key.der.tmp.{}", uuid::Uuid::new_v4()));
    std::fs::write(&cert_tmp, &cert_der)
        .map_err(|e| format!("Failed writing host TLS certificate: {e}"))?;
    std::fs::write(&key_tmp, &key_der)
        .map_err(|e| format!("Failed writing host TLS private key: {e}"))?;
    let _ = crate::store::config::restrict_path_to_owner(&key_tmp);
    let _ = std::fs::rename(&cert_tmp, &cert_path);
    let _ = std::fs::rename(&key_tmp, &key_path);
    let _ = crate::store::config::restrict_path_to_owner(&key_path);

    let fp = cert_sha256_fingerprint(&cert_der);
    Ok((cert_der, key_der, fp))
}

/// Builds a TLS 1.3-only `ServerConfig` backed by `ring` from DER cert & PKCS#8 key bytes.
pub fn build_server_tls_config(
    cert_der: Vec<u8>,
    key_der: Vec<u8>,
) -> Result<Arc<rustls::ServerConfig>, String> {
    build_server_tls_config_with_alpn(cert_der, key_der, &[])
}

/// Builds a TLS 1.3-only `ServerConfig` backed by `ring` with optional ALPN protocol IDs
/// (used by both TLS-over-TCP and QUIC `versyxdesk-v2`). Strictly disables 0-RTT early data.
pub fn build_server_tls_config_with_alpn(
    cert_der: Vec<u8>,
    key_der: Vec<u8>,
    alpn_protocols: &[&[u8]],
) -> Result<Arc<rustls::ServerConfig>, String> {
    crate::ensure_rustls_crypto_provider();
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let certs = vec![CertificateDer::from(cert_der)];
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key_der));
    let mut cfg = rustls::ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|e| format!("TLS protocol config error: {e}"))?
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .map_err(|e| format!("TLS server certificate error: {e}"))?;
    cfg.max_early_data_size = 0;
    cfg.send_tls13_tickets = 0;
    if !alpn_protocols.is_empty() {
        cfg.alpn_protocols = alpn_protocols.iter().map(|p| p.to_vec()).collect();
    }
    Ok(Arc::new(cfg))
}

#[derive(Debug)]
struct SelfSignedCertVerifier {
    provider: Arc<rustls::crypto::CryptoProvider>,
}

impl ServerCertVerifier for SelfSignedCertVerifier {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        // VersyxDesk Native hosts use self-signed peer certs over TLS 1.3 + HMAC-SHA256 shared-secret auth.
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

/// Builds a TLS 1.3-only `ClientConfig` backed by `ring`. Peer authenticity is enforced via
/// channel-bound mutual HMAC-SHA256 tied to the exact negotiated server leaf certificate SHA-256.
pub fn build_client_tls_config() -> Arc<rustls::ClientConfig> {
    build_client_tls_config_with_alpn(&[])
}

/// Builds a TLS 1.3-only `ClientConfig` backed by `ring` with optional ALPN protocol IDs
/// (used by both TLS-over-TCP and QUIC `versyxdesk-v2`). Strictly disables 0-RTT early data.
pub fn build_client_tls_config_with_alpn(alpn_protocols: &[&[u8]]) -> Arc<rustls::ClientConfig> {
    crate::ensure_rustls_crypto_provider();
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let verifier = Arc::new(SelfSignedCertVerifier {
        provider: provider.clone(),
    });
    let mut cfg = rustls::ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .expect("TLS 1.3 version")
        .dangerous()
        .with_custom_certificate_verifier(verifier)
        .with_no_client_auth();
    cfg.enable_early_data = false;
    cfg.resumption = rustls::client::Resumption::disabled();
    if !alpn_protocols.is_empty() {
        cfg.alpn_protocols = alpn_protocols.iter().map(|p| p.to_vec()).collect();
    }
    Arc::new(cfg)
}

/// Writes one length-prefixed framed `NativeMessage` onto an async stream.
pub async fn write_native_message<W: AsyncWrite + Unpin>(
    writer: &mut W,
    msg: &NativeMessage,
) -> Result<(), String> {
    // Zero-copy fast path for 60 FPS H.264/HEVC video frames (avoids allocating and copying the
    // Annex-B bitstream twice per frame).
    if let NativeMessage::VideoFrame(vf) = msg {
        if vf.width == 0
            || vf.height == 0
            || vf.width > MAX_NATIVE_FB_WIDTH
            || vf.height > MAX_NATIVE_FB_HEIGHT
        {
            return Err("VideoFrame dimensions out of bounds".into());
        }
        if vf.data.is_empty() || vf.data.len() > MAX_VIDEO_FRAME_BYTES {
            return Err(format!(
                "VideoFrame payload size {} out of bounds (1..={MAX_VIDEO_FRAME_BYTES})",
                vf.data.len()
            ));
        }
        let codec_id = vf
            .codec
            .to_video_wire_id()
            .ok_or_else(|| "VideoFrame cannot carry Tiles codec".to_string())?;
        let total_len = 1usize
            .checked_add(VIDEO_FRAME_HEADER_BYTES)
            .and_then(|n| n.checked_add(vf.data.len()))
            .ok_or_else(|| "Packet length overflow".to_string())?;
        if total_len > MAX_NATIVE_PACKET_BYTES {
            return Err(format!(
                "Outbound native packet exceeds {} bytes ({total_len})",
                MAX_NATIVE_PACKET_BYTES
            ));
        }
        let mut hdr = [0u8; 5 + VIDEO_FRAME_HEADER_BYTES];
        hdr[0..4].copy_from_slice(&(total_len as u32).to_be_bytes());
        hdr[4] = TAG_VIDEO_FRAME;
        hdr[5..13].copy_from_slice(&vf.seq.to_be_bytes());
        hdr[13..17].copy_from_slice(&vf.monitor_index.to_be_bytes());
        hdr[17..21].copy_from_slice(&vf.width.to_be_bytes());
        hdr[21..25].copy_from_slice(&vf.height.to_be_bytes());
        hdr[25] = codec_id;
        hdr[26] = if vf.is_keyframe {
            VIDEO_FRAME_FLAG_KEYFRAME
        } else {
            0
        };
        hdr[27..31].copy_from_slice(&vf.bitrate_kbps.min(VIDEO_MAX_BITRATE_KBPS).to_be_bytes());
        // Vectored write coalesces header + Annex-B bitstream into a single TLS 1.3 record on
        // unbuffered streams without copying the payload bytes.
        let mut hdr_off = 0usize;
        let mut data_off = 0usize;
        while hdr_off < hdr.len() || data_off < vf.data.len() {
            let written = if hdr_off < hdr.len() {
                let bufs = [
                    std::io::IoSlice::new(&hdr[hdr_off..]),
                    std::io::IoSlice::new(&vf.data[data_off..]),
                ];
                writer.write_vectored(&bufs).await
            } else {
                writer.write(&vf.data[data_off..]).await
            }
            .map_err(|e| format!("Native video frame write failed: {e}"))?;
            if written == 0 {
                return Err("Native video frame write returned EOF (0 bytes written)".into());
            }
            let hdr_rem = hdr.len() - hdr_off;
            if written <= hdr_rem {
                hdr_off += written;
            } else {
                hdr_off = hdr.len();
                data_off += written - hdr_rem;
            }
        }
        writer
            .flush()
            .await
            .map_err(|e| format!("Native flush failed: {e}"))?;
        return Ok(());
    }

    let (tag, payload) = encode_native_payload(msg)?;
    let total_len = payload
        .len()
        .checked_add(1)
        .ok_or_else(|| "Packet length overflow".to_string())?;
    if total_len > MAX_NATIVE_PACKET_BYTES {
        return Err(format!(
            "Outbound native packet exceeds {} bytes ({total_len})",
            MAX_NATIVE_PACKET_BYTES
        ));
    }
    let mut frame = Vec::with_capacity(4 + total_len);
    frame.extend_from_slice(&(total_len as u32).to_be_bytes());
    frame.push(tag);
    frame.extend_from_slice(&payload);
    writer
        .write_all(&frame)
        .await
        .map_err(|e| format!("Native write failed: {e}"))?;
    writer
        .flush()
        .await
        .map_err(|e| format!("Native flush failed: {e}"))?;
    Ok(())
}

/// Writes a `0x28 ClipboardImageSet` directly from a borrowed `NativeClipboardImage` without
/// copying the compressed PNG payload into an intermediate buffer.
pub async fn write_clipboard_image_set<W: AsyncWrite + Unpin>(
    writer: &mut W,
    img: &NativeClipboardImage,
) -> Result<(), String> {
    write_clipboard_image_frame(writer, TAG_CLIPBOARD_IMAGE_SET, img).await
}

async fn write_clipboard_image_frame<W: AsyncWrite + Unpin>(
    writer: &mut W,
    tag: u8,
    img: &NativeClipboardImage,
) -> Result<(), String> {
    crate::desktop::clipboard_image::validate_clipboard_png_payload(
        img.width,
        img.height,
        &img.png_bytes,
    )?;
    let total_len = 1usize
        .checked_add(8)
        .and_then(|n| n.checked_add(img.png_bytes.len()))
        .ok_or_else(|| "Packet length overflow".to_string())?;
    if total_len > MAX_NATIVE_PACKET_BYTES {
        return Err(format!(
            "Outbound native packet exceeds {} bytes ({total_len})",
            MAX_NATIVE_PACKET_BYTES
        ));
    }
    let mut header = [0u8; 13];
    header[0..4].copy_from_slice(&(total_len as u32).to_be_bytes());
    header[4] = tag;
    header[5..9].copy_from_slice(&img.width.to_be_bytes());
    header[9..13].copy_from_slice(&img.height.to_be_bytes());
    let mut hdr_off = 0usize;
    let mut body_off = 0usize;
    while hdr_off < header.len() || body_off < img.png_bytes.len() {
        let written = if hdr_off < header.len() {
            let bufs = [
                std::io::IoSlice::new(&header[hdr_off..]),
                std::io::IoSlice::new(&img.png_bytes[body_off..]),
            ];
            writer
                .write_vectored(&bufs)
                .await
                .map_err(|e| format!("Native write failed: {e}"))?
        } else {
            writer
                .write(&img.png_bytes[body_off..])
                .await
                .map_err(|e| format!("Native write failed: {e}"))?
        };
        if written == 0 {
            return Err("Native write failed: zero bytes written".into());
        }
        let hdr_rem = header.len() - hdr_off;
        if written <= hdr_rem {
            hdr_off += written;
        } else {
            hdr_off = header.len();
            body_off += written - hdr_rem;
        }
    }
    writer
        .flush()
        .await
        .map_err(|e| format!("Native flush failed: {e}"))?;
    Ok(())
}

/// Reads one length-prefixed framed `NativeMessage` along with its exact wire frame size in
/// bytes (`4 + total_len`), returning `Ok(None)` when the peer closes cleanly at a frame boundary.
pub async fn read_native_message_or_eof_with_size<R: AsyncRead + Unpin>(
    reader: &mut R,
    max_packet_bytes: usize,
) -> Result<Option<(NativeMessage, usize)>, String> {
    let mut first = [0u8; 1];
    match reader.read(&mut first).await {
        Ok(0) => return Ok(None),
        Ok(1) => {}
        Ok(_) => unreachable!(),
        Err(e) => return Err(format!("Native read length failed: {e}")),
    }
    let mut len_buf = [first[0], 0, 0, 0];
    reader
        .read_exact(&mut len_buf[1..])
        .await
        .map_err(|e| format!("Native read length failed: {e}"))?;
    let total_len = u32::from_be_bytes(len_buf) as usize;
    let limit = max_packet_bytes.min(MAX_NATIVE_PACKET_BYTES);
    if total_len == 0 || total_len > limit {
        return Err(format!("Invalid native packet length: {total_len}"));
    }
    let mut body = vec![0u8; total_len];
    reader
        .read_exact(&mut body)
        .await
        .map_err(|e| format!("Native read body failed: {e}"))?;
    let msg = decode_native_payload(body[0], &body[1..])?;
    Ok(Some((msg, total_len.saturating_add(4))))
}

/// Reads one length-prefixed framed `NativeMessage` with an explicit maximum packet byte cap,
/// returning `Ok(None)` when the peer closes cleanly at a frame boundary (e.g. TLS `close_notify`).
pub async fn read_native_message_or_eof_with_limit<R: AsyncRead + Unpin>(
    reader: &mut R,
    max_packet_bytes: usize,
) -> Result<Option<NativeMessage>, String> {
    read_native_message_or_eof_with_size(reader, max_packet_bytes)
        .await
        .map(|opt| opt.map(|(m, _)| m))
}

/// Reads one length-prefixed framed `NativeMessage`, returning `Ok(None)` on clean peer EOF.
pub async fn read_native_message_or_eof<R: AsyncRead + Unpin>(
    reader: &mut R,
) -> Result<Option<NativeMessage>, String> {
    read_native_message_or_eof_with_limit(reader, MAX_NATIVE_PACKET_BYTES).await
}

/// Reads one length-prefixed framed `NativeMessage` with an explicit maximum packet byte cap
/// (use `MAX_PREAUTH_PACKET_BYTES` before authentication to block pre-auth OOM DoS).
pub async fn read_native_message_with_limit<R: AsyncRead + Unpin>(
    reader: &mut R,
    max_packet_bytes: usize,
) -> Result<NativeMessage, String> {
    read_native_message_or_eof_with_limit(reader, max_packet_bytes)
        .await?
        .ok_or_else(|| "Native read length failed: unexpected EOF".to_string())
}

/// Reads one length-prefixed framed `NativeMessage` from an async stream.
pub async fn read_native_message<R: AsyncRead + Unpin>(
    reader: &mut R,
) -> Result<NativeMessage, String> {
    read_native_message_with_limit(reader, MAX_NATIVE_PACKET_BYTES).await
}

pub fn encode_native_payload(msg: &NativeMessage) -> Result<(u8, Vec<u8>), String> {
    match msg {
        NativeMessage::ServerHello(p) => Ok((
            TAG_SERVER_HELLO,
            serde_json::to_vec(p).map_err(|e| e.to_string())?,
        )),
        NativeMessage::ClientAuth(p) => Ok((
            TAG_CLIENT_AUTH,
            serde_json::to_vec(p).map_err(|e| e.to_string())?,
        )),
        NativeMessage::AuthResult(p) => Ok((
            TAG_AUTH_RESULT,
            serde_json::to_vec(p).map_err(|e| e.to_string())?,
        )),
        NativeMessage::MonitorsChanged(p) => Ok((
            TAG_MONITORS_CHANGED,
            serde_json::to_vec(p).map_err(|e| e.to_string())?,
        )),
        NativeMessage::ClipboardUpdate(text) => Ok((TAG_CLIPBOARD_UPDATE, text.as_bytes().to_vec())),
        NativeMessage::FileTransferAck(p) => Ok((
            TAG_FILE_TRANSFER_ACK,
            serde_json::to_vec(p).map_err(|e| e.to_string())?,
        )),
        NativeMessage::Pong(ts) => Ok((TAG_PONG, ts.to_be_bytes().to_vec())),
        NativeMessage::AudioFrame(af) => {
            if af.sample_rate != crate::desktop::audio::AUDIO_SAMPLE_RATE {
                return Err(format!(
                    "Unsupported native audio sample rate: {}",
                    af.sample_rate
                ));
            }
            if af.channels == 0 || af.channels > 2 {
                return Err(format!("Unsupported native audio channels: {}", af.channels));
            }
            let max_codec_bytes = match af.codec {
                AudioCodec::Opus => {
                    MAX_NATIVE_AUDIO_PACKET_BYTES.min(crate::desktop::audio::MAX_AUDIO_OPUS_PACKET_BYTES)
                }
            };
            if af.payload.is_empty() || af.payload.len() > max_codec_bytes {
                return Err(format!(
                    "Invalid native audio payload size: {} bytes",
                    af.payload.len()
                ));
            }
            let mut out = Vec::with_capacity(14 + af.payload.len());
            out.extend_from_slice(&af.seq.to_be_bytes());
            out.extend_from_slice(&af.timestamp_ms.to_be_bytes());
            out.extend_from_slice(&af.sample_rate.to_be_bytes());
            out.push(af.channels);
            out.push(af.codec as u8);
            out.extend_from_slice(&af.payload);
            Ok((TAG_AUDIO_FRAME, out))
        }
        NativeMessage::AudioStatus(p) => {
            let bytes = serde_json::to_vec(p).map_err(|e| e.to_string())?;
            if bytes.len() > MAX_PREAUTH_PACKET_BYTES {
                return Err("AudioStatus payload exceeds limit".into());
            }
            Ok((TAG_AUDIO_STATUS, bytes))
        }
        NativeMessage::ClipboardImageUpdate(img) => {
            crate::desktop::clipboard_image::validate_clipboard_png_payload(
                img.width,
                img.height,
                &img.png_bytes,
            )?;
            let mut out = Vec::with_capacity(8 + img.png_bytes.len());
            out.extend_from_slice(&img.width.to_be_bytes());
            out.extend_from_slice(&img.height.to_be_bytes());
            out.extend_from_slice(&img.png_bytes);
            Ok((TAG_CLIPBOARD_IMAGE_UPDATE, out))
        }
        NativeMessage::HostTelemetry(p) => {
            let bytes = serde_json::to_vec(&p.sanitized()).map_err(|e| e.to_string())?;
            if bytes.len() > MAX_NATIVE_TELEMETRY_BYTES {
                return Err("HostTelemetry payload exceeds limit".into());
            }
            Ok((TAG_HOST_TELEMETRY, bytes))
        }
        NativeMessage::DisconnectNotice(p) => {
            let bytes = serde_json::to_vec(p).map_err(|e| e.to_string())?;
            if bytes.len() > MAX_NATIVE_TELEMETRY_BYTES {
                return Err("DisconnectNotice payload exceeds limit".into());
            }
            Ok((TAG_DISCONNECT_NOTICE, bytes))
        }
        NativeMessage::UiTreeResponse(p) => {
            let clean = p.clone().sanitized();
            let bytes = serde_json::to_vec(&clean).map_err(|e| e.to_string())?;
            if bytes.len() > MAX_NATIVE_UI_RESPONSE_BYTES {
                return Err("UiTreeResponse payload exceeds 512 KiB limit".into());
            }
            Ok((TAG_UI_TREE_RESPONSE, bytes))
        }
        NativeMessage::HostUpdateStatus(p) => {
            let clean = p.clone().sanitized();
            let bytes = serde_json::to_vec(&clean).map_err(|e| e.to_string())?;
            if bytes.len() > MAX_NATIVE_HOST_UPDATE_STATUS_BYTES {
                return Err("HostUpdateStatus payload exceeds 4 KiB limit".into());
            }
            Ok((TAG_HOST_UPDATE_STATUS, bytes))
        }
        NativeMessage::CursorShapeUpdate(c) => {
            if !c.visible && (c.encoding != CursorBitmapEncoding::None || !c.payload.is_empty()) {
                return Err("Hidden CursorShapeUpdate must not carry bitmap payload".into());
            }
            match c.encoding {
                CursorBitmapEncoding::None => {
                    if !c.payload.is_empty() {
                        return Err("CursorShapeUpdate with encoding=None must have empty payload".into());
                    }
                }
                CursorBitmapEncoding::Lz4Rgba => {
                    if c.width == 0
                        || c.height == 0
                        || c.width > MAX_NATIVE_CURSOR_DIM
                        || c.height > MAX_NATIVE_CURSOR_DIM
                    {
                        return Err(format!(
                            "CursorShapeUpdate dimensions {}x{} out of bounds",
                            c.width, c.height
                        ));
                    }
                    if c.hotspot_x >= c.width || c.hotspot_y >= c.height {
                        return Err("CursorShapeUpdate hotspot out of bounds".into());
                    }
                    if c.payload.len() < 4
                        || c.payload.len() > MAX_NATIVE_CURSOR_PACKET_BYTES.saturating_sub(19)
                    {
                        return Err("CursorShapeUpdate LZ4 payload size out of bounds".into());
                    }
                }
            }
            let total_len = 19usize.saturating_add(c.payload.len());
            if total_len > MAX_NATIVE_CURSOR_PACKET_BYTES {
                return Err("CursorShapeUpdate exceeds packet limit".into());
            }
            let mut out = Vec::with_capacity(total_len);
            out.extend_from_slice(&c.shape_id.to_be_bytes());
            out.push(u8::from(c.visible));
            out.push(c.standard as u8);
            out.extend_from_slice(&c.width.to_be_bytes());
            out.extend_from_slice(&c.height.to_be_bytes());
            out.extend_from_slice(&c.hotspot_x.to_be_bytes());
            out.extend_from_slice(&c.hotspot_y.to_be_bytes());
            out.push(c.encoding as u8);
            out.extend_from_slice(&c.payload);
            Ok((TAG_CURSOR_SHAPE_UPDATE, out))
        }
        NativeMessage::FileListResponse(p) => {
            let clean = p.clone().sanitized();
            let bytes = serde_json::to_vec(&clean).map_err(|e| e.to_string())?;
            if bytes.len() > MAX_FILE_LIST_RESPONSE_BYTES {
                return Err("FileListResponse exceeds 64 KiB limit".into());
            }
            Ok((TAG_FILE_LIST_RESPONSE, bytes))
        }
        NativeMessage::FileChunkData(c) | NativeMessage::FileChunkUpload(c) => {
            if c.transfer_id == 0 {
                return Err("FileChunk requires non-zero transfer_id".into());
            }
            if c.data.len() > MAX_FILE_CHUNK_BYTES {
                return Err(format!(
                    "FileChunk data ({} bytes) exceeds {MAX_FILE_CHUNK_BYTES} byte limit",
                    c.data.len()
                ));
            }
            if c.offset > MAX_CHUNKED_FILE_BYTES
                || c.offset.saturating_add(c.data.len() as u64) > MAX_CHUNKED_FILE_BYTES
            {
                return Err("FileChunk offset exceeds maximum file size".into());
            }
            let tag = if matches!(msg, NativeMessage::FileChunkData(_)) {
                TAG_FILE_CHUNK_DATA
            } else {
                TAG_FILE_CHUNK_UPLOAD
            };
            let mut out = Vec::with_capacity(21 + c.data.len());
            out.extend_from_slice(&c.transfer_id.to_be_bytes());
            out.extend_from_slice(&c.seq.to_be_bytes());
            out.extend_from_slice(&c.offset.to_be_bytes());
            out.push(u8::from(c.eof));
            out.extend_from_slice(&c.data);
            Ok((tag, out))
        }
        NativeMessage::FileTransferEvent(p) => {
            let clean = p.clone().sanitized();
            let bytes = serde_json::to_vec(&clean).map_err(|e| e.to_string())?;
            if bytes.len() > MAX_FILE_TRANSFER_EVENT_BYTES {
                return Err("FileTransferEvent exceeds 4 KiB limit".into());
            }
            Ok((TAG_FILE_TRANSFER_EVENT, bytes))
        }
        NativeMessage::FileListRequest(p) => {
            let bytes = serde_json::to_vec(p).map_err(|e| e.to_string())?;
            if bytes.len() > MAX_FILE_LIST_REQUEST_BYTES {
                return Err("FileListRequest exceeds 256 B limit".into());
            }
            Ok((TAG_FILE_LIST_REQUEST, bytes))
        }
        NativeMessage::FileTransferBegin(p) => {
            let clean = p.clone().validated()?;
            let bytes = serde_json::to_vec(&clean).map_err(|e| e.to_string())?;
            if bytes.len() > MAX_FILE_TRANSFER_BEGIN_BYTES {
                return Err("FileTransferBegin exceeds 4 KiB limit".into());
            }
            Ok((TAG_FILE_TRANSFER_BEGIN, bytes))
        }
        NativeMessage::FileTransferCancel(p) => {
            let clean = p.clone().sanitized();
            let bytes = serde_json::to_vec(&clean).map_err(|e| e.to_string())?;
            if bytes.len() > MAX_FILE_TRANSFER_CANCEL_BYTES {
                return Err("FileTransferCancel exceeds 512 B limit".into());
            }
            Ok((TAG_FILE_TRANSFER_CANCEL, bytes))
        }
        NativeMessage::PowerActionRequest(p) => {
            let bytes = serde_json::to_vec(p).map_err(|e| e.to_string())?;
            if bytes.len() > MAX_POWER_ACTION_REQUEST_BYTES {
                return Err("PowerActionRequest exceeds 256 B limit".into());
            }
            Ok((TAG_POWER_ACTION_REQUEST, bytes))
        }
        NativeMessage::PowerActionResult(p) => {
            let clean = p.clone().sanitized();
            let bytes = serde_json::to_vec(&clean).map_err(|e| e.to_string())?;
            if bytes.len() > MAX_POWER_ACTION_RESULT_BYTES {
                return Err("PowerActionResult exceeds 1 KiB limit".into());
            }
            Ok((TAG_POWER_ACTION_RESULT, bytes))
        }
        NativeMessage::DisplayModeRequest(p) => {
            let clean = p.clone().validated()?;
            let bytes = serde_json::to_vec(&clean).map_err(|e| e.to_string())?;
            if bytes.len() > MAX_DISPLAY_MODE_REQUEST_BYTES {
                return Err("DisplayModeRequest exceeds 512 B limit".into());
            }
            Ok((TAG_DISPLAY_MODE_REQUEST, bytes))
        }
        NativeMessage::DisplayModeResponse(p) => {
            let clean = p.clone().sanitized();
            let bytes = serde_json::to_vec(&clean).map_err(|e| e.to_string())?;
            if bytes.len() > MAX_DISPLAY_MODE_RESPONSE_BYTES {
                return Err("DisplayModeResponse exceeds 8 KiB limit".into());
            }
            Ok((TAG_DISPLAY_MODE_RESPONSE, bytes))
        }
        NativeMessage::AuthPending(p) => {
            let clean = p.clone().sanitized();
            let bytes = serde_json::to_vec(&clean).map_err(|e| e.to_string())?;
            if bytes.len() > MAX_AUTH_PENDING_BYTES {
                return Err("AuthPending exceeds 256 B limit".into());
            }
            Ok((TAG_AUTH_PENDING, bytes))
        }
        NativeMessage::PrivacyCurtainRequest(p) => {
            let bytes = serde_json::to_vec(p).map_err(|e| e.to_string())?;
            if bytes.len() > MAX_PRIVACY_CURTAIN_REQUEST_BYTES {
                return Err("PrivacyCurtainRequest exceeds 128 B limit".into());
            }
            Ok((TAG_PRIVACY_CURTAIN_REQUEST, bytes))
        }
        NativeMessage::PrivacyCurtainStatus(p) => {
            let clean = p.clone().sanitized();
            let bytes = serde_json::to_vec(&clean).map_err(|e| e.to_string())?;
            if bytes.len() > MAX_PRIVACY_CURTAIN_STATUS_BYTES {
                return Err("PrivacyCurtainStatus exceeds 512 B limit".into());
            }
            Ok((TAG_PRIVACY_CURTAIN_STATUS, bytes))
        }
        NativeMessage::VideoCodecConfig(p) => {
            let clean = p.sanitized();
            let bytes = serde_json::to_vec(&clean).map_err(|e| e.to_string())?;
            if bytes.len() > MAX_VIDEO_CODEC_CONFIG_BYTES {
                return Err("VideoCodecConfig exceeds 256 B limit".into());
            }
            Ok((TAG_VIDEO_CODEC_CONFIG, bytes))
        }
        NativeMessage::VideoCodecStatus(p) => {
            let clean = p.clone().sanitized();
            let bytes = serde_json::to_vec(&clean).map_err(|e| e.to_string())?;
            if bytes.len() > MAX_VIDEO_CODEC_STATUS_BYTES {
                return Err("VideoCodecStatus exceeds 512 B limit".into());
            }
            Ok((TAG_VIDEO_CODEC_STATUS, bytes))
        }
        NativeMessage::WindowControlRequest(p) => {
            let clean = p.clone().validated()?;
            let bytes = serde_json::to_vec(&clean).map_err(|e| e.to_string())?;
            if bytes.len() > MAX_WINDOW_CONTROL_REQUEST_BYTES {
                return Err("WindowControlRequest exceeds 256 B limit".into());
            }
            Ok((TAG_WINDOW_CONTROL_REQUEST, bytes))
        }
        NativeMessage::WindowControlResponse(p) => {
            let clean = p.clone().sanitized();
            let bytes = serde_json::to_vec(&clean).map_err(|e| e.to_string())?;
            if bytes.len() > MAX_WINDOW_CONTROL_RESPONSE_BYTES {
                return Err("WindowControlResponse exceeds 16 KiB limit".into());
            }
            Ok((TAG_WINDOW_CONTROL_RESPONSE, bytes))
        }
        NativeMessage::VideoFrame(vf) => {
            if vf.codec == ActiveVideoCodec::Tiles {
                return Err("VideoFrame must specify H264 or HEVC codec".into());
            }
            if vf.width == 0
                || vf.height == 0
                || vf.width > MAX_NATIVE_FB_WIDTH
                || vf.height > MAX_NATIVE_FB_HEIGHT
            {
                return Err("VideoFrame dimensions out of bounds".into());
            }
            if vf.data.is_empty() || vf.data.len() > MAX_VIDEO_FRAME_BYTES {
                return Err(format!(
                    "VideoFrame payload size {} out of bounds (1..={MAX_VIDEO_FRAME_BYTES})",
                    vf.data.len()
                ));
            }
            let mut out = Vec::with_capacity(VIDEO_FRAME_HEADER_BYTES + vf.data.len());
            out.extend_from_slice(&vf.seq.to_be_bytes());
            out.extend_from_slice(&vf.monitor_index.to_be_bytes());
            out.extend_from_slice(&vf.width.to_be_bytes());
            out.extend_from_slice(&vf.height.to_be_bytes());
            out.push(vf.codec.wire_id());
            out.push(if vf.is_keyframe {
                VIDEO_FRAME_FLAG_KEYFRAME
            } else {
                0
            });
            out.extend_from_slice(&vf.bitrate_kbps.min(VIDEO_MAX_BITRATE_KBPS).to_be_bytes());
            out.extend_from_slice(&vf.data);
            Ok((TAG_VIDEO_FRAME, out))
        }
        NativeMessage::Ping(ts) => Ok((TAG_PING, ts.to_be_bytes().to_vec())),
        NativeMessage::SetAudio(enabled) => Ok((TAG_SET_AUDIO, vec![u8::from(*enabled)])),
        NativeMessage::UiTreeRequest(p) => {
            let clean = p.clone().sanitized();
            let bytes = serde_json::to_vec(&clean).map_err(|e| e.to_string())?;
            if bytes.len() > MAX_NATIVE_UI_REQUEST_BYTES {
                return Err("UiTreeRequest payload exceeds 4 KiB limit".into());
            }
            Ok((TAG_UI_TREE_REQUEST, bytes))
        }
        NativeMessage::HostUpdateRequest(p) => {
            let clean = p.clone().validated()?;
            let bytes = serde_json::to_vec(&clean).map_err(|e| e.to_string())?;
            if bytes.len() > MAX_NATIVE_HOST_UPDATE_REQUEST_BYTES {
                return Err("HostUpdateRequest payload exceeds 512 B limit".into());
            }
            Ok((TAG_HOST_UPDATE_REQUEST, bytes))
        }
        NativeMessage::SubscribeMonitors(p) => {
            let clean = SubscribeMonitorsPayload::new(p.monitors.clone());
            let bytes = serde_json::to_vec(&clean).map_err(|e| e.to_string())?;
            if bytes.len() > MAX_SUBSCRIBE_MONITORS_PACKET_BYTES {
                return Err("SubscribeMonitors payload exceeds 256 B limit".into());
            }
            Ok((TAG_SUBSCRIBE_MONITORS, bytes))
        }
        NativeMessage::MonitorMouseEvent {
            monitor_index,
            x,
            y,
            button_mask,
            wheel_delta_y,
            wheel_delta_x,
        } => {
            let mut out = Vec::with_capacity(17);
            out.extend_from_slice(&monitor_index.to_be_bytes());
            out.extend_from_slice(&x.to_be_bytes());
            out.extend_from_slice(&y.to_be_bytes());
            out.push(*button_mask);
            out.extend_from_slice(&wheel_delta_y.to_be_bytes());
            out.extend_from_slice(&wheel_delta_x.to_be_bytes());
            Ok((TAG_MONITOR_MOUSE_EVENT, out))
        }
        NativeMessage::ClipboardImageSet(img) => {
            crate::desktop::clipboard_image::validate_clipboard_png_payload(
                img.width,
                img.height,
                &img.png_bytes,
            )?;
            let mut out = Vec::with_capacity(8 + img.png_bytes.len());
            out.extend_from_slice(&img.width.to_be_bytes());
            out.extend_from_slice(&img.height.to_be_bytes());
            out.extend_from_slice(&img.png_bytes);
            Ok((TAG_CLIPBOARD_IMAGE_SET, out))
        }
        NativeMessage::ClipboardSet(text) => Ok((TAG_CLIPBOARD_SET, text.as_bytes().to_vec())),
        NativeMessage::SelectMonitor(idx) => Ok((TAG_SELECT_MONITOR, idx.to_be_bytes().to_vec())),
        NativeMessage::RequestKeyframe => Ok((TAG_REQUEST_KEYFRAME, Vec::new())),
        NativeMessage::MouseEvent {
            x,
            y,
            button_mask,
            wheel_delta_y,
            wheel_delta_x,
        } => {
            let mut out = Vec::with_capacity(13);
            out.extend_from_slice(&x.to_be_bytes());
            out.extend_from_slice(&y.to_be_bytes());
            out.push(*button_mask);
            out.extend_from_slice(&wheel_delta_y.to_be_bytes());
            out.extend_from_slice(&wheel_delta_x.to_be_bytes());
            Ok((TAG_MOUSE_EVENT, out))
        }
        NativeMessage::RelativeMouseEvent {
            dx,
            dy,
            button_mask,
            wheel_delta_y,
            wheel_delta_x,
        } => {
            let clamped_dx = (*dx).clamp(-RELATIVE_MOUSE_DELTA_MAX, RELATIVE_MOUSE_DELTA_MAX);
            let clamped_dy = (*dy).clamp(-RELATIVE_MOUSE_DELTA_MAX, RELATIVE_MOUSE_DELTA_MAX);
            let clean_mask = *button_mask & RELATIVE_MOUSE_BUTTON_MASK;
            let mut out = Vec::with_capacity(RELATIVE_MOUSE_EVENT_PAYLOAD_BYTES);
            out.extend_from_slice(&clamped_dx.to_be_bytes());
            out.extend_from_slice(&clamped_dy.to_be_bytes());
            out.push(clean_mask);
            out.extend_from_slice(&wheel_delta_y.to_be_bytes());
            out.extend_from_slice(&wheel_delta_x.to_be_bytes());
            Ok((TAG_RELATIVE_MOUSE_EVENT, out))
        }
        NativeMessage::PenEvent(ev) => {
            let clean = ev.sanitized();
            let mut out = Vec::with_capacity(PEN_EVENT_PAYLOAD_BYTES);
            out.extend_from_slice(&clean.monitor_index.to_be_bytes());
            out.extend_from_slice(&clean.x.to_be_bytes());
            out.extend_from_slice(&clean.y.to_be_bytes());
            out.push(clean.phase as u8);
            out.push(clean.pen_flags);
            out.extend_from_slice(&clean.pressure.to_be_bytes());
            out.push(clean.tilt_x as u8);
            out.push(clean.tilt_y as u8);
            out.extend_from_slice(&clean.rotation.to_be_bytes());
            Ok((TAG_PEN_EVENT, out))
        }
        NativeMessage::PinchGestureEvent(ev) => {
            let clean = ev.sanitized();
            let mut out = Vec::with_capacity(PINCH_GESTURE_EVENT_PAYLOAD_BYTES);
            out.extend_from_slice(&clean.monitor_index.to_be_bytes());
            out.extend_from_slice(&clean.x.to_be_bytes());
            out.extend_from_slice(&clean.y.to_be_bytes());
            out.push(clean.phase as u8);
            out.push(clean.flags);
            out.extend_from_slice(&clean.scale_delta_ppm.to_be_bytes());
            Ok((TAG_PINCH_GESTURE_EVENT, out))
        }
        NativeMessage::AnnotationEvent(ev) => {
            let clean = ev.clone().sanitized();
            let bytes = serde_json::to_vec(&clean).map_err(|e| e.to_string())?;
            if bytes.len() > MAX_ANNOTATION_EVENT_BYTES {
                return Err("AnnotationEvent payload exceeds 4 KiB limit".into());
            }
            Ok((TAG_ANNOTATION_EVENT, bytes))
        }
        NativeMessage::SupportChatMessage(msg) => {
            let clean = msg.clone().validated()?;
            let bytes = serde_json::to_vec(&clean).map_err(|e| e.to_string())?;
            if bytes.len() > MAX_SUPPORT_CHAT_MESSAGE_BYTES {
                return Err("SupportChatMessage payload exceeds 4 KiB limit".into());
            }
            Ok((TAG_SUPPORT_CHAT_MESSAGE, bytes))
        }
        NativeMessage::AnnotationStatus(st) => {
            let clean = st.clone().sanitized();
            let bytes = serde_json::to_vec(&clean).map_err(|e| e.to_string())?;
            if bytes.len() > MAX_ANNOTATION_STATUS_BYTES {
                return Err("AnnotationStatus payload exceeds 512 B limit".into());
            }
            Ok((TAG_ANNOTATION_STATUS, bytes))
        }
        NativeMessage::SupportChatEvent(ev) => {
            let clean = ev.clone().sanitized();
            let bytes = serde_json::to_vec(&clean).map_err(|e| e.to_string())?;
            if bytes.len() > MAX_SUPPORT_CHAT_EVENT_BYTES {
                return Err("SupportChatEvent payload exceeds 4 KiB limit".into());
            }
            Ok((TAG_SUPPORT_CHAT_EVENT, bytes))
        }
        NativeMessage::ShellControl(ctrl) => {
            let clean = ctrl.clone().validated()?;
            let bytes = serde_json::to_vec(&clean).map_err(|e| e.to_string())?;
            if bytes.len() > MAX_SHELL_CONTROL_BYTES {
                return Err("ShellControl payload exceeds 1 KiB limit".into());
            }
            Ok((TAG_SHELL_CONTROL, bytes))
        }
        NativeMessage::ShellInput(io) | NativeMessage::ShellOutput(io) => {
            if io.shell_id == 0 {
                return Err("Shell I/O frame requires non-zero shell_id".into());
            }
            if io.data.is_empty() || io.data.len() > MAX_SHELL_IO_BYTES {
                return Err(format!(
                    "Shell I/O payload length {} out of bounds (1..={MAX_SHELL_IO_BYTES})",
                    io.data.len()
                ));
            }
            let tag = if matches!(msg, NativeMessage::ShellInput(_)) {
                TAG_SHELL_INPUT
            } else {
                TAG_SHELL_OUTPUT
            };
            let mut out = Vec::with_capacity(4 + io.data.len());
            out.extend_from_slice(&io.shell_id.to_be_bytes());
            out.extend_from_slice(&io.data);
            Ok((tag, out))
        }
        NativeMessage::ShellEvent(ev) => {
            let clean = ev.clone().sanitized();
            let bytes = serde_json::to_vec(&clean).map_err(|e| e.to_string())?;
            if bytes.len() > MAX_SHELL_EVENT_BYTES {
                return Err("ShellEvent payload exceeds 1 KiB limit".into());
            }
            Ok((TAG_SHELL_EVENT, bytes))
        }
        NativeMessage::FileBrowserRequest(req) => {
            let clean = req.clone().validated()?;
            let bytes = serde_json::to_vec(&clean).map_err(|e| e.to_string())?;
            if bytes.len() > MAX_FILE_BROWSER_REQUEST_BYTES {
                return Err("FileBrowserRequest payload exceeds 4 KiB limit".into());
            }
            Ok((TAG_FILE_BROWSER_REQUEST, bytes))
        }
        NativeMessage::FileBrowserResponse(resp) => {
            let clean = resp.clone().sanitized();
            let bytes = serde_json::to_vec(&clean).map_err(|e| e.to_string())?;
            if bytes.len() > MAX_FILE_BROWSER_RESPONSE_BYTES {
                return Err("FileBrowserResponse payload exceeds 128 KiB limit".into());
            }
            Ok((TAG_FILE_BROWSER_RESPONSE, bytes))
        }
        NativeMessage::TouchEvent(ev) => {
            let clean = ev.clone().validated()?;
            let mut out = Vec::with_capacity(
                TOUCH_EVENT_HEADER_BYTES + clean.contacts.len() * TOUCH_CONTACT_WIRE_BYTES,
            );
            out.extend_from_slice(&clean.monitor_index.to_be_bytes());
            out.push(clean.contacts.len() as u8);
            for c in &clean.contacts {
                out.extend_from_slice(&c.contact_id.to_be_bytes());
                out.push(c.phase as u8);
                out.push(c.flags & TOUCH_FLAGS_MASK);
                out.extend_from_slice(&c.x.to_be_bytes());
                out.extend_from_slice(&c.y.to_be_bytes());
                out.extend_from_slice(&c.contact_width.to_be_bytes());
                out.extend_from_slice(&c.contact_height.to_be_bytes());
                out.extend_from_slice(&c.pressure.to_be_bytes());
            }
            Ok((TAG_TOUCH_EVENT, out))
        }
        NativeMessage::GamepadEvent(ev) => {
            let clean = ev.validated()?;
            let mut out = Vec::with_capacity(GAMEPAD_EVENT_PAYLOAD_BYTES);
            out.push(clean.slot);
            out.push(if clean.connected {
                GAMEPAD_FLAG_CONNECTED
            } else {
                0
            });
            out.push(0); // reserved
            out.extend_from_slice(&clean.buttons.to_be_bytes());
            out.push(clean.left_trigger);
            out.push(clean.right_trigger);
            out.extend_from_slice(&clean.thumb_lx.to_be_bytes());
            out.extend_from_slice(&clean.thumb_ly.to_be_bytes());
            out.extend_from_slice(&clean.thumb_rx.to_be_bytes());
            out.extend_from_slice(&clean.thumb_ry.to_be_bytes());
            out.extend_from_slice(&clean.seq.to_be_bytes());
            Ok((TAG_GAMEPAD_EVENT, out))
        }
        NativeMessage::GamepadStatus(status) => {
            let clean = status.clone().sanitized();
            let bytes = serde_json::to_vec(&clean).map_err(|e| e.to_string())?;
            if bytes.len() > MAX_GAMEPAD_STATUS_BYTES {
                return Err("GamepadStatus exceeds 512 B limit".into());
            }
            Ok((TAG_GAMEPAD_STATUS, bytes))
        }
        NativeMessage::KeyEvent { keysym, pressed } => {
            let mut out = Vec::with_capacity(5);
            out.extend_from_slice(&keysym.to_be_bytes());
            out.push(u8::from(*pressed));
            Ok((TAG_KEY_EVENT, out))
        }
        NativeMessage::FileUpload { filename, data } => {
            let name_bytes = filename.as_bytes();
            if name_bytes.len() > u16::MAX as usize {
                return Err("Filename too long".into());
            }
            if data.len() > MAX_NATIVE_FILE_BYTES {
                return Err(format!("File exceeds {} MB limit", MAX_NATIVE_FILE_BYTES / (1024 * 1024)));
            }
            let mut out = Vec::with_capacity(2 + name_bytes.len() + data.len());
            out.extend_from_slice(&(name_bytes.len() as u16).to_be_bytes());
            out.extend_from_slice(name_bytes);
            out.extend_from_slice(data);
            Ok((TAG_FILE_UPLOAD, out))
        }
        NativeMessage::FrameUpdate(fu) => {
            let moves_cap = fu.moves.len().min(u16::MAX as usize);
            let tiles_cap = fu.tiles.len().min(u16::MAX as usize);
            let payload_est: usize = 24
                + moves_cap * 24
                + fu.tiles
                    .iter()
                    .take(tiles_cap)
                    .map(|t| 21 + t.payload.len())
                    .sum::<usize>();
            let mut out = Vec::with_capacity(payload_est);
            out.extend_from_slice(&fu.seq.to_be_bytes());
            out.extend_from_slice(&fu.width.to_be_bytes());
            out.extend_from_slice(&fu.height.to_be_bytes());
            out.extend_from_slice(&fu.monitor_index.to_be_bytes());
            out.extend_from_slice(&(moves_cap as u16).to_be_bytes());
            out.extend_from_slice(&(tiles_cap as u16).to_be_bytes());
            for m in fu.moves.iter().take(moves_cap) {
                out.extend_from_slice(&m.src_x.to_be_bytes());
                out.extend_from_slice(&m.src_y.to_be_bytes());
                out.extend_from_slice(&m.dst_x.to_be_bytes());
                out.extend_from_slice(&m.dst_y.to_be_bytes());
                out.extend_from_slice(&m.w.to_be_bytes());
                out.extend_from_slice(&m.h.to_be_bytes());
            }
            for t in fu.tiles.iter().take(tiles_cap) {
                out.extend_from_slice(&t.x.to_be_bytes());
                out.extend_from_slice(&t.y.to_be_bytes());
                out.extend_from_slice(&t.w.to_be_bytes());
                out.extend_from_slice(&t.h.to_be_bytes());
                out.push(t.encoding as u8);
                out.extend_from_slice(&(t.payload.len() as u32).to_be_bytes());
                out.extend_from_slice(&t.payload);
            }
            Ok((TAG_FRAME_UPDATE, out))
        }
    }
}

pub fn decode_native_payload(tag: u8, data: &[u8]) -> Result<NativeMessage, String> {
    match tag {
        TAG_SERVER_HELLO => Ok(NativeMessage::ServerHello(
            serde_json::from_slice(data).map_err(|e| format!("Invalid ServerHello: {e}"))?,
        )),
        TAG_CLIENT_AUTH => Ok(NativeMessage::ClientAuth(
            serde_json::from_slice(data).map_err(|e| format!("Invalid ClientAuth: {e}"))?,
        )),
        TAG_AUTH_RESULT => Ok(NativeMessage::AuthResult(
            serde_json::from_slice(data).map_err(|e| format!("Invalid AuthResult: {e}"))?,
        )),
        TAG_MONITORS_CHANGED => Ok(NativeMessage::MonitorsChanged(
            serde_json::from_slice(data).map_err(|e| format!("Invalid MonitorsChanged: {e}"))?,
        )),
        TAG_CLIPBOARD_UPDATE => {
            if data.len() > MAX_NATIVE_CLIPBOARD_BYTES {
                return Err("ClipboardUpdate exceeds 1 MiB limit".into());
            }
            Ok(NativeMessage::ClipboardUpdate(
                String::from_utf8_lossy(data).into_owned(),
            ))
        }
        TAG_FILE_TRANSFER_ACK => Ok(NativeMessage::FileTransferAck(
            serde_json::from_slice(data).map_err(|e| format!("Invalid FileTransferAck: {e}"))?,
        )),
        TAG_PONG => {
            if data.len() < 8 {
                return Err("Truncated Pong".into());
            }
            Ok(NativeMessage::Pong(u64::from_be_bytes(
                data[0..8].try_into().unwrap(),
            )))
        }
        TAG_AUDIO_FRAME => {
            if data.len() < 15 {
                return Err("Truncated AudioFrame".into());
            }
            let seq = u32::from_be_bytes(data[0..4].try_into().unwrap());
            let timestamp_ms = u32::from_be_bytes(data[4..8].try_into().unwrap());
            let sample_rate = u32::from_be_bytes(data[8..12].try_into().unwrap());
            let channels = data[12];
            let codec = AudioCodec::from_u8(data[13])
                .ok_or_else(|| format!("Unknown audio codec {}", data[13]))?;
            if sample_rate != crate::desktop::audio::AUDIO_SAMPLE_RATE {
                return Err(format!("Unsupported audio sample rate {sample_rate}"));
            }
            if channels == 0 || channels > 2 {
                return Err(format!("Unsupported audio channel count {channels}"));
            }
            let payload = &data[14..];
            let max_codec_bytes = match codec {
                AudioCodec::Opus => {
                    MAX_NATIVE_AUDIO_PACKET_BYTES.min(crate::desktop::audio::MAX_AUDIO_OPUS_PACKET_BYTES)
                }
            };
            if payload.is_empty() || payload.len() > max_codec_bytes {
                return Err(format!(
                    "Invalid AudioFrame payload length: {} bytes",
                    payload.len()
                ));
            }
            Ok(NativeMessage::AudioFrame(NativeAudioFrame {
                seq,
                timestamp_ms,
                sample_rate,
                channels,
                codec,
                payload: payload.to_vec(),
            }))
        }
        TAG_AUDIO_STATUS => {
            if data.len() > MAX_PREAUTH_PACKET_BYTES {
                return Err("AudioStatus exceeds packet limit".into());
            }
            Ok(NativeMessage::AudioStatus(
                serde_json::from_slice(data).map_err(|e| format!("Invalid AudioStatus: {e}"))?,
            ))
        }
        TAG_CLIPBOARD_IMAGE_UPDATE | TAG_CLIPBOARD_IMAGE_SET => {
            if data.len() < 8 {
                return Err("Truncated ClipboardImage header".into());
            }
            let width = u32::from_be_bytes([data[0], data[1], data[2], data[3]]);
            let height = u32::from_be_bytes([data[4], data[5], data[6], data[7]]);
            let png = &data[8..];
            crate::desktop::clipboard_image::validate_clipboard_png_payload(width, height, png)?;
            let img = NativeClipboardImage {
                width,
                height,
                png_bytes: png.to_vec(),
            };
            if tag == TAG_CLIPBOARD_IMAGE_UPDATE {
                Ok(NativeMessage::ClipboardImageUpdate(img))
            } else {
                Ok(NativeMessage::ClipboardImageSet(img))
            }
        }
        TAG_HOST_TELEMETRY => {
            if data.len() > MAX_NATIVE_TELEMETRY_BYTES {
                return Err("HostTelemetry exceeds packet limit".into());
            }
            let payload: HostTelemetryPayload =
                serde_json::from_slice(data).map_err(|e| format!("Invalid HostTelemetry: {e}"))?;
            Ok(NativeMessage::HostTelemetry(payload.sanitized()))
        }
        TAG_DISCONNECT_NOTICE => {
            if data.len() > MAX_NATIVE_TELEMETRY_BYTES {
                return Err("DisconnectNotice exceeds packet limit".into());
            }
            let payload: DisconnectNoticePayload = serde_json::from_slice(data)
                .map_err(|e| format!("Invalid DisconnectNotice: {e}"))?;
            Ok(NativeMessage::DisconnectNotice(payload))
        }
        TAG_UI_TREE_RESPONSE => {
            if data.len() > MAX_NATIVE_UI_RESPONSE_BYTES {
                return Err("UiTreeResponse exceeds 512 KiB limit".into());
            }
            let payload: UiTreeResponsePayload = serde_json::from_slice(data)
                .map_err(|e| format!("Invalid UiTreeResponse: {e}"))?;
            Ok(NativeMessage::UiTreeResponse(payload.sanitized()))
        }
        TAG_HOST_UPDATE_STATUS => {
            if data.len() > MAX_NATIVE_HOST_UPDATE_STATUS_BYTES {
                return Err("HostUpdateStatus exceeds 4 KiB limit".into());
            }
            let payload: HostUpdateStatusPayload = serde_json::from_slice(data)
                .map_err(|e| format!("Invalid HostUpdateStatus: {e}"))?;
            Ok(NativeMessage::HostUpdateStatus(payload.sanitized()))
        }
        TAG_CURSOR_SHAPE_UPDATE => {
            if data.len() < 19 || data.len() > MAX_NATIVE_CURSOR_PACKET_BYTES {
                return Err(format!(
                    "Invalid CursorShapeUpdate length: {} bytes",
                    data.len()
                ));
            }
            let shape_id = u64::from_be_bytes(data[0..8].try_into().unwrap());
            if data[8] > 1 {
                return Err(format!("Invalid CursorShapeUpdate flags byte 0x{:02x}", data[8]));
            }
            let visible = data[8] != 0;
            let standard = StandardCursorKind::from_u8(data[9])
                .ok_or_else(|| format!("Unknown cursor standard kind {}", data[9]))?;
            let width = u16::from_be_bytes(data[10..12].try_into().unwrap());
            let height = u16::from_be_bytes(data[12..14].try_into().unwrap());
            let hotspot_x = u16::from_be_bytes(data[14..16].try_into().unwrap());
            let hotspot_y = u16::from_be_bytes(data[16..18].try_into().unwrap());
            let encoding = CursorBitmapEncoding::from_u8(data[18])
                .ok_or_else(|| format!("Unknown cursor bitmap encoding {}", data[18]))?;
            let payload = &data[19..];
            if !visible && (encoding != CursorBitmapEncoding::None || !payload.is_empty()) {
                return Err("Hidden CursorShapeUpdate must not carry bitmap payload".into());
            }
            match encoding {
                CursorBitmapEncoding::None => {
                    if !payload.is_empty() {
                        return Err("CursorShapeUpdate with encoding=None has trailing bytes".into());
                    }
                }
                CursorBitmapEncoding::Lz4Rgba => {
                    if width == 0
                        || height == 0
                        || width > MAX_NATIVE_CURSOR_DIM
                        || height > MAX_NATIVE_CURSOR_DIM
                    {
                        return Err(format!(
                            "CursorShapeUpdate dimensions {width}x{height} out of bounds"
                        ));
                    }
                    if hotspot_x >= width || hotspot_y >= height {
                        return Err("CursorShapeUpdate hotspot out of bounds".into());
                    }
                    if payload.len() < 4 {
                        return Err("Truncated CursorShapeUpdate LZ4 payload".into());
                    }
                }
            }
            Ok(NativeMessage::CursorShapeUpdate(NativeCursorShapeUpdate {
                shape_id,
                visible,
                standard,
                width,
                height,
                hotspot_x,
                hotspot_y,
                encoding,
                payload: payload.to_vec(),
            }))
        }
        TAG_UI_TREE_REQUEST => {
            if data.len() > MAX_NATIVE_UI_REQUEST_BYTES {
                return Err("UiTreeRequest exceeds 4 KiB limit".into());
            }
            let payload: UiTreeRequestPayload = serde_json::from_slice(data)
                .map_err(|e| format!("Invalid UiTreeRequest: {e}"))?;
            Ok(NativeMessage::UiTreeRequest(payload.sanitized()))
        }
        TAG_HOST_UPDATE_REQUEST => {
            if data.len() > MAX_NATIVE_HOST_UPDATE_REQUEST_BYTES {
                return Err("HostUpdateRequest exceeds 512 B limit".into());
            }
            let payload: HostUpdateRequestPayload = serde_json::from_slice(data)
                .map_err(|e| format!("Invalid HostUpdateRequest: {e}"))?;
            Ok(NativeMessage::HostUpdateRequest(payload.validated()?))
        }
        TAG_SUBSCRIBE_MONITORS => {
            if data.len() > MAX_SUBSCRIBE_MONITORS_PACKET_BYTES {
                return Err("SubscribeMonitors exceeds 256 B limit".into());
            }
            let payload: SubscribeMonitorsPayload = serde_json::from_slice(data)
                .map_err(|e| format!("Invalid SubscribeMonitors: {e}"))?;
            if payload.monitors.len() > MAX_SUBSCRIBED_MONITORS {
                return Err(format!(
                    "SubscribeMonitors monitor count {} exceeds max {}",
                    payload.monitors.len(),
                    MAX_SUBSCRIBED_MONITORS
                ));
            }
            Ok(NativeMessage::SubscribeMonitors(
                SubscribeMonitorsPayload::new(payload.monitors),
            ))
        }
        TAG_MONITOR_MOUSE_EVENT => {
            if data.len() != 17 {
                return Err(format!(
                    "Invalid MonitorMouseEvent length {} (expected 17)",
                    data.len()
                ));
            }
            Ok(NativeMessage::MonitorMouseEvent {
                monitor_index: u32::from_be_bytes(data[0..4].try_into().unwrap()),
                x: i32::from_be_bytes(data[4..8].try_into().unwrap()),
                y: i32::from_be_bytes(data[8..12].try_into().unwrap()),
                button_mask: data[12],
                wheel_delta_y: i16::from_be_bytes(data[13..15].try_into().unwrap()),
                wheel_delta_x: i16::from_be_bytes(data[15..17].try_into().unwrap()),
            })
        }
        TAG_PING => {
            if data.len() < 8 {
                return Err("Truncated Ping".into());
            }
            Ok(NativeMessage::Ping(u64::from_be_bytes(
                data[0..8].try_into().unwrap(),
            )))
        }
        TAG_SET_AUDIO => {
            if data.len() != 1 {
                return Err(format!("Invalid SetAudio payload length: {}", data.len()));
            }
            Ok(NativeMessage::SetAudio(data[0] != 0))
        }
        TAG_CLIPBOARD_SET => {
            if data.len() > MAX_NATIVE_CLIPBOARD_BYTES {
                return Err("ClipboardSet exceeds 1 MiB limit".into());
            }
            Ok(NativeMessage::ClipboardSet(
                String::from_utf8_lossy(data).into_owned(),
            ))
        }
        TAG_SELECT_MONITOR => {
            if data.len() < 4 {
                return Err("Truncated SelectMonitor".into());
            }
            Ok(NativeMessage::SelectMonitor(u32::from_be_bytes(
                data[0..4].try_into().unwrap(),
            )))
        }
        TAG_REQUEST_KEYFRAME => Ok(NativeMessage::RequestKeyframe),
        TAG_MOUSE_EVENT => {
            if data.len() < 13 {
                return Err("Truncated MouseEvent".into());
            }
            Ok(NativeMessage::MouseEvent {
                x: i32::from_be_bytes(data[0..4].try_into().unwrap()),
                y: i32::from_be_bytes(data[4..8].try_into().unwrap()),
                button_mask: data[8],
                wheel_delta_y: i16::from_be_bytes(data[9..11].try_into().unwrap()),
                wheel_delta_x: i16::from_be_bytes(data[11..13].try_into().unwrap()),
            })
        }
        TAG_RELATIVE_MOUSE_EVENT => {
            if data.len() != RELATIVE_MOUSE_EVENT_PAYLOAD_BYTES {
                return Err(format!(
                    "Invalid RelativeMouseEvent length {} (expected {RELATIVE_MOUSE_EVENT_PAYLOAD_BYTES})",
                    data.len()
                ));
            }
            Ok(NativeMessage::RelativeMouseEvent {
                dx: i32::from_be_bytes(data[0..4].try_into().unwrap())
                    .clamp(-RELATIVE_MOUSE_DELTA_MAX, RELATIVE_MOUSE_DELTA_MAX),
                dy: i32::from_be_bytes(data[4..8].try_into().unwrap())
                    .clamp(-RELATIVE_MOUSE_DELTA_MAX, RELATIVE_MOUSE_DELTA_MAX),
                button_mask: data[8] & RELATIVE_MOUSE_BUTTON_MASK,
                wheel_delta_y: i16::from_be_bytes(data[9..11].try_into().unwrap()),
                wheel_delta_x: i16::from_be_bytes(data[11..13].try_into().unwrap()),
            })
        }
        TAG_PEN_EVENT => {
            if data.len() != PEN_EVENT_PAYLOAD_BYTES {
                return Err(format!(
                    "Invalid PenEvent length {} (expected {PEN_EVENT_PAYLOAD_BYTES})",
                    data.len()
                ));
            }
            let phase = PenPhase::from_u8(data[12])
                .ok_or_else(|| format!("Invalid PenEvent phase {}", data[12]))?;
            Ok(NativeMessage::PenEvent(
                NativePenEvent {
                    monitor_index: u32::from_be_bytes(data[0..4].try_into().unwrap()),
                    x: i32::from_be_bytes(data[4..8].try_into().unwrap()),
                    y: i32::from_be_bytes(data[8..12].try_into().unwrap()),
                    phase,
                    pen_flags: data[13],
                    pressure: u16::from_be_bytes(data[14..16].try_into().unwrap()),
                    tilt_x: data[16] as i8,
                    tilt_y: data[17] as i8,
                    rotation: u16::from_be_bytes(data[18..20].try_into().unwrap()),
                }
                .sanitized(),
            ))
        }
        TAG_PINCH_GESTURE_EVENT => {
            if data.len() != PINCH_GESTURE_EVENT_PAYLOAD_BYTES {
                return Err(format!(
                    "Invalid PinchGestureEvent length {} (expected {PINCH_GESTURE_EVENT_PAYLOAD_BYTES})",
                    data.len()
                ));
            }
            let phase = PinchPhase::from_u8(data[12])
                .ok_or_else(|| format!("Invalid PinchGestureEvent phase {}", data[12]))?;
            Ok(NativeMessage::PinchGestureEvent(
                NativePinchGestureEvent {
                    monitor_index: u32::from_be_bytes(data[0..4].try_into().unwrap()),
                    x: i32::from_be_bytes(data[4..8].try_into().unwrap()),
                    y: i32::from_be_bytes(data[8..12].try_into().unwrap()),
                    phase,
                    flags: data[13],
                    scale_delta_ppm: i32::from_be_bytes(data[14..18].try_into().unwrap()),
                }
                .sanitized(),
            ))
        }
        TAG_KEY_EVENT => {
            if data.len() < 5 {
                return Err("Truncated KeyEvent".into());
            }
            Ok(NativeMessage::KeyEvent {
                keysym: u32::from_be_bytes(data[0..4].try_into().unwrap()),
                pressed: data[4] != 0,
            })
        }
        TAG_FILE_UPLOAD => {
            if data.len() < 2 {
                return Err("Truncated FileUpload".into());
            }
            let name_len = u16::from_be_bytes(data[0..2].try_into().unwrap()) as usize;
            let payload_start = 2usize
                .checked_add(name_len)
                .ok_or_else(|| "FileUpload filename length overflow".to_string())?;
            if payload_start > data.len() {
                return Err("Truncated FileUpload filename".into());
            }
            let filename = String::from_utf8_lossy(&data[2..payload_start]).into_owned();
            let file_bytes = data[payload_start..].to_vec();
            if file_bytes.len() > MAX_NATIVE_FILE_BYTES {
                return Err("FileUpload exceeds 25 MB limit".into());
            }
            Ok(NativeMessage::FileUpload {
                filename,
                data: file_bytes,
            })
        }
        TAG_FRAME_UPDATE => {
            if data.len() < 24 {
                return Err("Truncated FrameUpdate header".into());
            }
            let seq = u64::from_be_bytes(data[0..8].try_into().unwrap());
            let width = u32::from_be_bytes(data[8..12].try_into().unwrap());
            let height = u32::from_be_bytes(data[12..16].try_into().unwrap());
            let monitor_index = u32::from_be_bytes(data[16..20].try_into().unwrap());
            let move_count = u16::from_be_bytes(data[20..22].try_into().unwrap()) as usize;
            let tile_count = u16::from_be_bytes(data[22..24].try_into().unwrap()) as usize;

            if move_count > MAX_NATIVE_MOVES_PER_FRAME {
                return Err(format!(
                    "FrameUpdate move_count {move_count} exceeds max {MAX_NATIVE_MOVES_PER_FRAME}"
                ));
            }
            if tile_count > MAX_NATIVE_TILES_PER_FRAME {
                return Err(format!(
                    "FrameUpdate tile_count {tile_count} exceeds max {MAX_NATIVE_TILES_PER_FRAME}"
                ));
            }

            let mut off = 24usize;
            let mut moves = Vec::with_capacity(move_count);
            for _ in 0..move_count {
                let next_off = off
                    .checked_add(24)
                    .ok_or_else(|| "MoveRect offset overflow".to_string())?;
                if next_off > data.len() {
                    return Err("Truncated MoveRect".into());
                }
                moves.push(MoveRect {
                    src_x: i32::from_be_bytes(data[off..off + 4].try_into().unwrap()),
                    src_y: i32::from_be_bytes(data[off + 4..off + 8].try_into().unwrap()),
                    dst_x: i32::from_be_bytes(data[off + 8..off + 12].try_into().unwrap()),
                    dst_y: i32::from_be_bytes(data[off + 12..off + 16].try_into().unwrap()),
                    w: u32::from_be_bytes(data[off + 16..off + 20].try_into().unwrap()),
                    h: u32::from_be_bytes(data[off + 20..off + 24].try_into().unwrap()),
                });
                off = next_off;
            }

            let mut tiles = Vec::with_capacity(tile_count);
            for _ in 0..tile_count {
                let hdr_end = off
                    .checked_add(21)
                    .ok_or_else(|| "DirtyTile header offset overflow".to_string())?;
                if hdr_end > data.len() {
                    return Err("Truncated DirtyTile header".into());
                }
                let x = u32::from_be_bytes(data[off..off + 4].try_into().unwrap());
                let y = u32::from_be_bytes(data[off + 4..off + 8].try_into().unwrap());
                let w = u32::from_be_bytes(data[off + 8..off + 12].try_into().unwrap());
                let h = u32::from_be_bytes(data[off + 12..off + 16].try_into().unwrap());
                let encoding = TileEncoding::from_u8(data[off + 16])
                    .ok_or_else(|| format!("Unknown tile encoding {}", data[off + 16]))?;
                let len = u32::from_be_bytes(data[off + 17..off + 21].try_into().unwrap()) as usize;
                off = hdr_end;
                let payload_end = off
                    .checked_add(len)
                    .ok_or_else(|| "DirtyTile payload offset overflow".to_string())?;
                if payload_end > data.len() {
                    return Err("Truncated DirtyTile payload".into());
                }
                tiles.push(DirtyTile {
                    x,
                    y,
                    w,
                    h,
                    encoding,
                    payload: data[off..payload_end].to_vec(),
                });
                off = payload_end;
            }

            Ok(NativeMessage::FrameUpdate(NativeFrameUpdate {
                seq,
                width,
                height,
                monitor_index,
                moves,
                tiles,
            }))
        }
        TAG_FILE_LIST_RESPONSE => {
            if data.len() > MAX_FILE_LIST_RESPONSE_BYTES {
                return Err("FileListResponse exceeds 64 KiB limit".into());
            }
            let payload: FileListResponsePayload = serde_json::from_slice(data)
                .map_err(|e| format!("Invalid FileListResponse: {e}"))?;
            Ok(NativeMessage::FileListResponse(payload.sanitized()))
        }
        TAG_FILE_CHUNK_DATA | TAG_FILE_CHUNK_UPLOAD => {
            if data.len() < 21 || data.len() > 21 + MAX_FILE_CHUNK_BYTES {
                return Err(format!("Invalid FileChunk length: {} bytes", data.len()));
            }
            let transfer_id = u64::from_be_bytes(data[0..8].try_into().unwrap());
            if transfer_id == 0 {
                return Err("FileChunk transfer_id must be non-zero".into());
            }
            let seq = u32::from_be_bytes(data[8..12].try_into().unwrap());
            let offset = u64::from_be_bytes(data[12..20].try_into().unwrap());
            let flags = data[20];
            if flags & !0x01 != 0 {
                return Err(format!("Invalid FileChunk flags byte 0x{flags:02x}"));
            }
            let eof = (flags & 0x01) != 0;
            let payload = &data[21..];
            if offset > MAX_CHUNKED_FILE_BYTES
                || offset.saturating_add(payload.len() as u64) > MAX_CHUNKED_FILE_BYTES
            {
                return Err("FileChunk offset exceeds maximum file size".into());
            }
            let chunk = FileChunkPayload {
                transfer_id,
                seq,
                offset,
                eof,
                data: payload.to_vec(),
            };
            if tag == TAG_FILE_CHUNK_DATA {
                Ok(NativeMessage::FileChunkData(chunk))
            } else {
                Ok(NativeMessage::FileChunkUpload(chunk))
            }
        }
        TAG_FILE_TRANSFER_EVENT => {
            if data.len() > MAX_FILE_TRANSFER_EVENT_BYTES {
                return Err("FileTransferEvent exceeds 4 KiB limit".into());
            }
            let payload: FileTransferEventPayload = serde_json::from_slice(data)
                .map_err(|e| format!("Invalid FileTransferEvent: {e}"))?;
            Ok(NativeMessage::FileTransferEvent(payload.sanitized()))
        }
        TAG_FILE_LIST_REQUEST => {
            if data.len() > MAX_FILE_LIST_REQUEST_BYTES {
                return Err("FileListRequest exceeds 256 B limit".into());
            }
            let payload: FileListRequestPayload = serde_json::from_slice(data)
                .map_err(|e| format!("Invalid FileListRequest: {e}"))?;
            Ok(NativeMessage::FileListRequest(payload))
        }
        TAG_FILE_TRANSFER_BEGIN => {
            if data.len() > MAX_FILE_TRANSFER_BEGIN_BYTES {
                return Err("FileTransferBegin exceeds 4 KiB limit".into());
            }
            let payload: FileTransferBeginPayload = serde_json::from_slice(data)
                .map_err(|e| format!("Invalid FileTransferBegin: {e}"))?;
            Ok(NativeMessage::FileTransferBegin(payload.validated()?))
        }
        TAG_FILE_TRANSFER_CANCEL => {
            if data.len() > MAX_FILE_TRANSFER_CANCEL_BYTES {
                return Err("FileTransferCancel exceeds 512 B limit".into());
            }
            let payload: FileTransferCancelPayload = serde_json::from_slice(data)
                .map_err(|e| format!("Invalid FileTransferCancel: {e}"))?;
            Ok(NativeMessage::FileTransferCancel(payload.sanitized()))
        }
        TAG_POWER_ACTION_REQUEST => {
            if data.len() > MAX_POWER_ACTION_REQUEST_BYTES {
                return Err("PowerActionRequest exceeds 256 B limit".into());
            }
            let payload: PowerActionRequestPayload = serde_json::from_slice(data)
                .map_err(|e| format!("Invalid PowerActionRequest: {e}"))?;
            Ok(NativeMessage::PowerActionRequest(payload))
        }
        TAG_POWER_ACTION_RESULT => {
            if data.len() > MAX_POWER_ACTION_RESULT_BYTES {
                return Err("PowerActionResult exceeds 1 KiB limit".into());
            }
            let payload: PowerActionResultPayload = serde_json::from_slice(data)
                .map_err(|e| format!("Invalid PowerActionResult: {e}"))?;
            Ok(NativeMessage::PowerActionResult(payload.sanitized()))
        }
        TAG_DISPLAY_MODE_REQUEST => {
            if data.len() > MAX_DISPLAY_MODE_REQUEST_BYTES {
                return Err("DisplayModeRequest exceeds 512 B limit".into());
            }
            let payload: DisplayModeRequestPayload = serde_json::from_slice(data)
                .map_err(|e| format!("Invalid DisplayModeRequest: {e}"))?;
            Ok(NativeMessage::DisplayModeRequest(payload.validated()?))
        }
        TAG_DISPLAY_MODE_RESPONSE => {
            if data.len() > MAX_DISPLAY_MODE_RESPONSE_BYTES {
                return Err("DisplayModeResponse exceeds 8 KiB limit".into());
            }
            let payload: DisplayModeResponsePayload = serde_json::from_slice(data)
                .map_err(|e| format!("Invalid DisplayModeResponse: {e}"))?;
            Ok(NativeMessage::DisplayModeResponse(payload.sanitized()))
        }
        TAG_WINDOW_CONTROL_REQUEST => {
            if data.len() > MAX_WINDOW_CONTROL_REQUEST_BYTES {
                return Err("WindowControlRequest exceeds 256 B limit".into());
            }
            let payload: WindowControlRequestPayload = serde_json::from_slice(data)
                .map_err(|e| format!("Invalid WindowControlRequest: {e}"))?;
            Ok(NativeMessage::WindowControlRequest(payload.validated()?))
        }
        TAG_WINDOW_CONTROL_RESPONSE => {
            if data.len() > MAX_WINDOW_CONTROL_RESPONSE_BYTES {
                return Err("WindowControlResponse exceeds 16 KiB limit".into());
            }
            let payload: WindowControlResponsePayload = serde_json::from_slice(data)
                .map_err(|e| format!("Invalid WindowControlResponse: {e}"))?;
            if payload.windows.len() > MAX_REMOTE_WINDOWS {
                return Err(format!(
                    "WindowControlResponse window count {} exceeds max {MAX_REMOTE_WINDOWS}",
                    payload.windows.len()
                ));
            }
            Ok(NativeMessage::WindowControlResponse(payload.sanitized()))
        }
        TAG_AUTH_PENDING => {
            if data.len() > MAX_AUTH_PENDING_BYTES {
                return Err("AuthPending exceeds 256 B limit".into());
            }
            let payload: AuthPendingPayload = serde_json::from_slice(data)
                .map_err(|e| format!("Invalid AuthPending: {e}"))?;
            Ok(NativeMessage::AuthPending(payload.sanitized()))
        }
        TAG_PRIVACY_CURTAIN_REQUEST => {
            if data.len() > MAX_PRIVACY_CURTAIN_REQUEST_BYTES {
                return Err("PrivacyCurtainRequest exceeds 128 B limit".into());
            }
            let payload: PrivacyCurtainRequestPayload = serde_json::from_slice(data)
                .map_err(|e| format!("Invalid PrivacyCurtainRequest: {e}"))?;
            Ok(NativeMessage::PrivacyCurtainRequest(payload))
        }
        TAG_PRIVACY_CURTAIN_STATUS => {
            if data.len() > MAX_PRIVACY_CURTAIN_STATUS_BYTES {
                return Err("PrivacyCurtainStatus exceeds 512 B limit".into());
            }
            let payload: PrivacyCurtainStatusPayload = serde_json::from_slice(data)
                .map_err(|e| format!("Invalid PrivacyCurtainStatus: {e}"))?;
            Ok(NativeMessage::PrivacyCurtainStatus(payload.sanitized()))
        }
        TAG_VIDEO_CODEC_CONFIG => {
            if data.len() > MAX_VIDEO_CODEC_CONFIG_BYTES {
                return Err("VideoCodecConfig exceeds 256 B limit".into());
            }
            let payload: VideoCodecConfigPayload = serde_json::from_slice(data)
                .map_err(|e| format!("Invalid VideoCodecConfig: {e}"))?;
            Ok(NativeMessage::VideoCodecConfig(payload.sanitized()))
        }
        TAG_VIDEO_CODEC_STATUS => {
            if data.len() > MAX_VIDEO_CODEC_STATUS_BYTES {
                return Err("VideoCodecStatus exceeds 512 B limit".into());
            }
            let payload: VideoCodecStatusPayload = serde_json::from_slice(data)
                .map_err(|e| format!("Invalid VideoCodecStatus: {e}"))?;
            Ok(NativeMessage::VideoCodecStatus(payload.sanitized()))
        }
        TAG_VIDEO_FRAME => {
            if data.len() <= VIDEO_FRAME_HEADER_BYTES
                || data.len() > VIDEO_FRAME_HEADER_BYTES + MAX_VIDEO_FRAME_BYTES
            {
                return Err("VideoFrame length out of bounds".into());
            }
            let seq = u64::from_be_bytes(data[0..8].try_into().unwrap());
            let monitor_index = u32::from_be_bytes(data[8..12].try_into().unwrap());
            let width = u32::from_be_bytes(data[12..16].try_into().unwrap());
            let height = u32::from_be_bytes(data[16..20].try_into().unwrap());
            if width == 0
                || height == 0
                || width > MAX_NATIVE_FB_WIDTH
                || height > MAX_NATIVE_FB_HEIGHT
            {
                return Err("VideoFrame dimensions out of bounds".into());
            }
            let codec = ActiveVideoCodec::from_video_wire_id(data[20])
                .ok_or_else(|| format!("Invalid VideoFrame codec id {}", data[20]))?;
            let is_keyframe = (data[21] & VIDEO_FRAME_FLAG_KEYFRAME) != 0;
            let bitrate_kbps =
                u32::from_be_bytes(data[22..26].try_into().unwrap()).min(VIDEO_MAX_BITRATE_KBPS);
            Ok(NativeMessage::VideoFrame(NativeVideoFrame {
                seq,
                monitor_index,
                width,
                height,
                codec,
                is_keyframe,
                bitrate_kbps,
                data: data[VIDEO_FRAME_HEADER_BYTES..].to_vec(),
            }))
        }
        TAG_ANNOTATION_EVENT => {
            if data.len() > MAX_ANNOTATION_EVENT_BYTES {
                return Err("AnnotationEvent exceeds 4 KiB limit".into());
            }
            let payload: AnnotationEventPayload = serde_json::from_slice(data)
                .map_err(|e| format!("Invalid AnnotationEvent: {e}"))?;
            Ok(NativeMessage::AnnotationEvent(payload.sanitized()))
        }
        TAG_SUPPORT_CHAT_MESSAGE => {
            if data.len() > MAX_SUPPORT_CHAT_MESSAGE_BYTES {
                return Err("SupportChatMessage exceeds 4 KiB limit".into());
            }
            let payload: SupportChatMessagePayload = serde_json::from_slice(data)
                .map_err(|e| format!("Invalid SupportChatMessage: {e}"))?;
            Ok(NativeMessage::SupportChatMessage(payload.validated()?))
        }
        TAG_ANNOTATION_STATUS => {
            if data.len() > MAX_ANNOTATION_STATUS_BYTES {
                return Err("AnnotationStatus exceeds 512 B limit".into());
            }
            let payload: AnnotationStatusPayload = serde_json::from_slice(data)
                .map_err(|e| format!("Invalid AnnotationStatus: {e}"))?;
            Ok(NativeMessage::AnnotationStatus(payload.sanitized()))
        }
        TAG_SUPPORT_CHAT_EVENT => {
            if data.len() > MAX_SUPPORT_CHAT_EVENT_BYTES {
                return Err("SupportChatEvent exceeds 4 KiB limit".into());
            }
            let payload: SupportChatEventPayload = serde_json::from_slice(data)
                .map_err(|e| format!("Invalid SupportChatEvent: {e}"))?;
            Ok(NativeMessage::SupportChatEvent(payload.sanitized()))
        }
        TAG_SHELL_CONTROL => {
            if data.len() > MAX_SHELL_CONTROL_BYTES {
                return Err("ShellControl exceeds 1 KiB limit".into());
            }
            let payload: ShellControlPayload = serde_json::from_slice(data)
                .map_err(|e| format!("Invalid ShellControl: {e}"))?;
            Ok(NativeMessage::ShellControl(payload.validated()?))
        }
        TAG_SHELL_INPUT | TAG_SHELL_OUTPUT => {
            if data.len() < 5 || data.len() > 4 + MAX_SHELL_IO_BYTES {
                return Err(format!("Invalid Shell I/O length: {} bytes", data.len()));
            }
            let shell_id = u32::from_be_bytes([data[0], data[1], data[2], data[3]]);
            if shell_id == 0 {
                return Err("Shell I/O shell_id must be non-zero".into());
            }
            let io = ShellIoPayload {
                shell_id,
                data: data[4..].to_vec(),
            };
            if tag == TAG_SHELL_INPUT {
                Ok(NativeMessage::ShellInput(io))
            } else {
                Ok(NativeMessage::ShellOutput(io))
            }
        }
        TAG_SHELL_EVENT => {
            if data.len() > MAX_SHELL_EVENT_BYTES {
                return Err("ShellEvent exceeds 1 KiB limit".into());
            }
            let payload: ShellEventPayload = serde_json::from_slice(data)
                .map_err(|e| format!("Invalid ShellEvent: {e}"))?;
            Ok(NativeMessage::ShellEvent(payload.sanitized()))
        }
        TAG_FILE_BROWSER_REQUEST => {
            if data.len() > MAX_FILE_BROWSER_REQUEST_BYTES {
                return Err("FileBrowserRequest exceeds 4 KiB limit".into());
            }
            let payload: FileBrowserRequestPayload = serde_json::from_slice(data)
                .map_err(|e| format!("Invalid FileBrowserRequest: {e}"))?;
            Ok(NativeMessage::FileBrowserRequest(payload.validated()?))
        }
        TAG_FILE_BROWSER_RESPONSE => {
            if data.len() > MAX_FILE_BROWSER_RESPONSE_BYTES {
                return Err("FileBrowserResponse exceeds 128 KiB limit".into());
            }
            let payload: FileBrowserResponsePayload = serde_json::from_slice(data)
                .map_err(|e| format!("Invalid FileBrowserResponse: {e}"))?;
            Ok(NativeMessage::FileBrowserResponse(payload.sanitized()))
        }
        TAG_TOUCH_EVENT => {
            if data.len() < TOUCH_EVENT_HEADER_BYTES + TOUCH_CONTACT_WIRE_BYTES
                || data.len() > MAX_TOUCH_EVENT_PAYLOAD_BYTES
            {
                return Err(format!("Invalid TouchEvent length: {} bytes", data.len()));
            }
            let monitor_index = u32::from_be_bytes(data[0..4].try_into().unwrap());
            let count = data[4] as usize;
            if count == 0 || count > MAX_TOUCH_CONTACTS_PER_EVENT {
                return Err(format!(
                    "Invalid TouchEvent contact count {count} (expected 1..={MAX_TOUCH_CONTACTS_PER_EVENT})"
                ));
            }
            let expected_len = TOUCH_EVENT_HEADER_BYTES + count * TOUCH_CONTACT_WIRE_BYTES;
            if data.len() != expected_len {
                return Err(format!(
                    "Invalid TouchEvent length {} for {count} contacts (expected {expected_len})",
                    data.len()
                ));
            }
            let mut contacts = Vec::with_capacity(count);
            for idx in 0..count {
                let off = TOUCH_EVENT_HEADER_BYTES + idx * TOUCH_CONTACT_WIRE_BYTES;
                let contact_id = u32::from_be_bytes(data[off..off + 4].try_into().unwrap());
                let phase = TouchPhase::from_u8(data[off + 4])
                    .ok_or_else(|| format!("Invalid TouchEvent phase {}", data[off + 4]))?;
                let flags = data[off + 5] & TOUCH_FLAGS_MASK;
                let x = i32::from_be_bytes(data[off + 6..off + 10].try_into().unwrap());
                let y = i32::from_be_bytes(data[off + 10..off + 14].try_into().unwrap());
                let contact_width = u16::from_be_bytes(data[off + 14..off + 16].try_into().unwrap());
                let contact_height =
                    u16::from_be_bytes(data[off + 16..off + 18].try_into().unwrap());
                let pressure = u16::from_be_bytes(data[off + 18..off + 20].try_into().unwrap());
                contacts.push(TouchContact {
                    contact_id,
                    phase,
                    flags,
                    x,
                    y,
                    contact_width,
                    contact_height,
                    pressure,
                });
            }
            Ok(NativeMessage::TouchEvent(
                TouchEventPayload {
                    monitor_index,
                    contacts,
                }
                .validated()?,
            ))
        }
        TAG_GAMEPAD_EVENT => {
            if data.len() != GAMEPAD_EVENT_PAYLOAD_BYTES {
                return Err(format!(
                    "Invalid GamepadEvent length {} (expected {GAMEPAD_EVENT_PAYLOAD_BYTES})",
                    data.len()
                ));
            }
            let slot = data[0];
            if slot >= MAX_GAMEPAD_SLOTS {
                return Err(format!("Invalid GamepadEvent slot {slot}"));
            }
            let connected = (data[1] & GAMEPAD_FLAG_CONNECTED) != 0;
            let buttons = u16::from_be_bytes(data[3..5].try_into().unwrap());
            let left_trigger = data[5];
            let right_trigger = data[6];
            let thumb_lx = i16::from_be_bytes(data[7..9].try_into().unwrap());
            let thumb_ly = i16::from_be_bytes(data[9..11].try_into().unwrap());
            let thumb_rx = i16::from_be_bytes(data[11..13].try_into().unwrap());
            let thumb_ry = i16::from_be_bytes(data[13..15].try_into().unwrap());
            let seq = u16::from_be_bytes(data[15..17].try_into().unwrap());
            Ok(NativeMessage::GamepadEvent(
                GamepadEventPayload {
                    slot,
                    connected,
                    buttons,
                    left_trigger,
                    right_trigger,
                    thumb_lx,
                    thumb_ly,
                    thumb_rx,
                    thumb_ry,
                    seq,
                }
                .validated()?,
            ))
        }
        TAG_GAMEPAD_STATUS => {
            if data.len() > MAX_GAMEPAD_STATUS_BYTES {
                return Err("GamepadStatus exceeds 512 B limit".into());
            }
            let payload: GamepadStatusPayload = serde_json::from_slice(data)
                .map_err(|e| format!("Invalid GamepadStatus: {e}"))?;
            Ok(NativeMessage::GamepadStatus(payload.sanitized()))
        }
        other => Err(format!("Unknown native message tag 0x{other:02x}")),
    }
}

/// Reusable host-side scratch buffers avoiding per-tile multi-MB allocations at 60 FPS.
#[derive(Default)]
pub struct TileEncodeScratch {
    rgb: Vec<u8>,
    rgba: Vec<u8>,
    lz4_out: Vec<u8>,
}

impl TileEncodeScratch {
    /// Reclaims oversized full-screen Tile buffers (> 8 MiB) when switching into Video mode where
    /// lossless polish only encodes 256 px strips (~3.9 MiB).
    pub fn shrink_for_video_mode(&mut self) {
        const CAP_BYTES: usize = 8 * 1024 * 1024;
        if self.rgb.capacity() > CAP_BYTES {
            self.rgb = Vec::new();
        }
        if self.rgba.capacity() > CAP_BYTES {
            self.rgba = Vec::new();
        }
        if self.lz4_out.capacity() > CAP_BYTES {
            self.lz4_out = Vec::new();
        }
    }
}

/// Reusable client-side scratch buffer avoiding per-tile allocations during LZ4/JPEG decode.
#[derive(Default)]
pub struct FrameDecodeScratch {
    tile_rgba: Vec<u8>,
}

/// Encodes a dirty rectangle directly from a DXGI/GDI BGRA8888 surface (with arbitrary row pitch),
/// reusing `scratch` buffers to eliminate per-tile allocations at 60 FPS.
#[allow(clippy::too_many_arguments)]
pub fn encode_dirty_tile_from_bgra_with_scratch(
    bgra: &[u8],
    row_pitch: usize,
    fb_w: u32,
    fb_h: u32,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    jpeg_quality: u8,
    scratch: &mut TileEncodeScratch,
) -> Option<DirtyTile> {
    if x >= fb_w || y >= fb_h || w == 0 || h == 0 {
        return None;
    }
    let cw = w.min(fb_w - x);
    let ch = h.min(fb_h - y);
    let pixel_count = (cw as usize).checked_mul(ch as usize)?;
    if pixel_count == 0 {
        return None;
    }

    let use_jpeg = pixel_count > LZ4_TILE_PIXEL_THRESHOLD && jpeg_quality > 0 && jpeg_quality < 100;
    if use_jpeg {
        let rgb_len = pixel_count.checked_mul(3)?;
        scratch.rgb.resize(rgb_len, 0);
        let row_rgb_bytes = (cw as usize) * 3;
        for row in 0..ch as usize {
            let row_start = (y as usize + row).checked_mul(row_pitch)?.checked_add((x as usize) * 4)?;
            let row_end = row_start.checked_add((cw as usize) * 4)?;
            if row_end > bgra.len() {
                return None;
            }
            let src_pixels = bgra[row_start..row_end].as_chunks::<4>().0;
            let dst_pixels = scratch.rgb[row * row_rgb_bytes..(row + 1) * row_rgb_bytes]
                .as_chunks_mut::<3>()
                .0;
            for (dst, src) in dst_pixels.iter_mut().zip(src_pixels.iter()) {
                dst[0] = src[2];
                dst[1] = src[1];
                dst[2] = src[0];
            }
        }
        let mut out = Vec::with_capacity((pixel_count / 4).max(1024));
        let enc = JpegEncoder::new_with_quality(Cursor::new(&mut out), jpeg_quality.clamp(40, 95));
        if enc
            .write_image(&scratch.rgb, cw, ch, ColorType::Rgb8.into())
            .is_ok()
        {
            return Some(DirtyTile {
                x,
                y,
                w: cw,
                h: ch,
                encoding: TileEncoding::Jpeg,
                payload: out,
            });
        }
    }

    let rgba_len = pixel_count.checked_mul(4)?;
    scratch.rgba.resize(rgba_len, 0);
    let row_rgba_bytes = (cw as usize) * 4;
    for row in 0..ch as usize {
        let row_start = (y as usize + row).checked_mul(row_pitch)?.checked_add((x as usize) * 4)?;
        let row_end = row_start.checked_add(row_rgba_bytes)?;
        if row_end > bgra.len() {
            return None;
        }
        let src_pixels = bgra[row_start..row_end].as_chunks::<4>().0;
        let dst_pixels = scratch.rgba[row * row_rgba_bytes..(row + 1) * row_rgba_bytes]
            .as_chunks_mut::<4>()
            .0;
        for (dst, src) in dst_pixels.iter_mut().zip(src_pixels.iter()) {
            dst[0] = src[2];
            dst[1] = src[1];
            dst[2] = src[0];
            dst[3] = 255;
        }
    }
    let max_lz4 = lz4_flex::block::get_maximum_output_size(scratch.rgba.len());
    let needed = 4usize.checked_add(max_lz4)?;
    if scratch.lz4_out.len() < needed {
        scratch.lz4_out.resize(needed, 0);
    }
    let rgba_len_u32 = u32::try_from(scratch.rgba.len()).ok()?;
    scratch.lz4_out[0..4].copy_from_slice(&rgba_len_u32.to_le_bytes());
    let compressed_len =
        lz4_flex::block::compress_into(&scratch.rgba, &mut scratch.lz4_out[4..needed]).ok()?;
    let total_lz4_len = 4 + compressed_len;
    if total_lz4_len < scratch.rgba.len() {
        Some(DirtyTile {
            x,
            y,
            w: cw,
            h: ch,
            encoding: TileEncoding::Lz4Rgba,
            payload: scratch.lz4_out[..total_lz4_len].to_vec(),
        })
    } else {
        Some(DirtyTile {
            x,
            y,
            w: cw,
            h: ch,
            encoding: TileEncoding::RawRgba,
            payload: scratch.rgba.clone(),
        })
    }
}

/// Convenience wrapper for encoding a dirty rectangle from BGRA8888 without an external scratch buffer.
#[allow(clippy::too_many_arguments)]
pub fn encode_dirty_tile_from_bgra(
    bgra: &[u8],
    row_pitch: usize,
    fb_w: u32,
    fb_h: u32,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    jpeg_quality: u8,
) -> Option<DirtyTile> {
    let mut scratch = TileEncodeScratch::default();
    encode_dirty_tile_from_bgra_with_scratch(
        bgra,
        row_pitch,
        fb_w,
        fb_h,
        x,
        y,
        w,
        h,
        jpeg_quality,
        &mut scratch,
    )
}

/// Encodes a dirty rectangle from a tightly-packed RGBA8888 framebuffer (useful for tests & non-DXGI sources).
#[allow(clippy::too_many_arguments)]
pub fn encode_dirty_tile_from_rgba(
    rgba_src: &[u8],
    fb_w: u32,
    fb_h: u32,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    jpeg_quality: u8,
) -> Option<DirtyTile> {
    if x >= fb_w || y >= fb_h || w == 0 || h == 0 {
        return None;
    }
    let cw = w.min(fb_w - x);
    let ch = h.min(fb_h - y);
    let pixel_count = (cw as usize).checked_mul(ch as usize)?;
    let row_pitch = (fb_w as usize) * 4;

    let use_jpeg = pixel_count > LZ4_TILE_PIXEL_THRESHOLD && jpeg_quality > 0 && jpeg_quality < 100;
    if use_jpeg {
        let mut rgb = Vec::with_capacity(pixel_count * 3);
        for row in 0..ch as usize {
            let row_start = (y as usize + row) * row_pitch + (x as usize) * 4;
            let row_end = row_start + (cw as usize) * 4;
            if row_end > rgba_src.len() {
                return None;
            }
            for px4 in rgba_src[row_start..row_end].as_chunks::<4>().0 {
                rgb.extend_from_slice(&[px4[0], px4[1], px4[2]]);
            }
        }
        let mut out = Vec::with_capacity((pixel_count / 4).max(1024));
        let enc = JpegEncoder::new_with_quality(Cursor::new(&mut out), jpeg_quality.clamp(40, 95));
        if enc.write_image(&rgb, cw, ch, ColorType::Rgb8.into()).is_ok() {
            return Some(DirtyTile {
                x,
                y,
                w: cw,
                h: ch,
                encoding: TileEncoding::Jpeg,
                payload: out,
            });
        }
    }

    let mut tile = Vec::with_capacity(pixel_count * 4);
    for row in 0..ch as usize {
        let row_start = (y as usize + row) * row_pitch + (x as usize) * 4;
        let row_end = row_start + (cw as usize) * 4;
        if row_end > rgba_src.len() {
            return None;
        }
        tile.extend_from_slice(&rgba_src[row_start..row_end]);
    }
    let compressed = lz4_flex::compress_prepend_size(&tile);
    if compressed.len() < tile.len() {
        Some(DirtyTile {
            x,
            y,
            w: cw,
            h: ch,
            encoding: TileEncoding::Lz4Rgba,
            payload: compressed,
        })
    } else {
        Some(DirtyTile {
            x,
            y,
            w: cw,
            h: ch,
            encoding: TileEncoding::RawRgba,
            payload: tile,
        })
    }
}

/// Applies a decoded `NativeFrameUpdate` (`MoveRect`s + `DirtyTile`s) directly into a client RGBA8888
/// framebuffer with zero-alloc in-place `copy_within` moves, SIMD `zune-jpeg` direct RGBA decoding,
/// and strict per-frame DoS / JPEG-bomb bounds.
pub fn apply_frame_update_to_rgba_with_scratch(
    buf: &mut Vec<u8>,
    cur_w: &mut u32,
    cur_h: &mut u32,
    update: &NativeFrameUpdate,
    scratch: &mut FrameDecodeScratch,
) -> Result<(), String> {
    if update.width == 0
        || update.height == 0
        || update.width > MAX_NATIVE_FB_WIDTH
        || update.height > MAX_NATIVE_FB_HEIGHT
    {
        return Err(format!(
            "Invalid native framebuffer dimensions {}x{}",
            update.width, update.height
        ));
    }
    if update.moves.len() > MAX_NATIVE_MOVES_PER_FRAME {
        return Err(format!(
            "FrameUpdate move count {} exceeds limit {}",
            update.moves.len(),
            MAX_NATIVE_MOVES_PER_FRAME
        ));
    }
    if update.tiles.len() > MAX_NATIVE_TILES_PER_FRAME {
        return Err(format!(
            "FrameUpdate tile count {} exceeds limit {}",
            update.tiles.len(),
            MAX_NATIVE_TILES_PER_FRAME
        ));
    }

    let w = update.width;
    let h = update.height;
    let expected_fb_bytes = (w as usize)
        .checked_mul(h as usize)
        .and_then(|p| p.checked_mul(4))
        .ok_or_else(|| "Framebuffer dimensions overflow".to_string())?;

    if *cur_w != w || *cur_h != h || buf.len() != expected_fb_bytes {
        buf.clear();
        buf.resize(expected_fb_bytes, 0);
        for px4 in buf.as_chunks_mut::<4>().0 {
            px4[3] = 255;
        }
        *cur_w = w;
        *cur_h = h;
    }

    let stride = (w as usize) * 4;

    // 1. Apply GPU MoveRects in-place via zero-alloc `copy_within` (overlap-safe row direction)
    for m in &update.moves {
        if m.w == 0 || m.h == 0 || m.src_x < 0 || m.src_y < 0 || m.dst_x < 0 || m.dst_y < 0 {
            continue;
        }
        let sx = m.src_x as u32;
        let sy = m.src_y as u32;
        let dx = m.dst_x as u32;
        let dy = m.dst_y as u32;
        if sx >= w || sy >= h || dx >= w || dy >= h {
            continue;
        }
        let cw = m.w.min(w - sx).min(w - dx) as usize;
        let ch = m.h.min(h - sy).min(h - dy) as usize;
        if cw == 0 || ch == 0 || (sx == dx && sy == dy) {
            continue;
        }
        let row_bytes = cw * 4;
        if dy > sy {
            for row in (0..ch).rev() {
                let s_off = (sy as usize + row) * stride + (sx as usize) * 4;
                let d_off = (dy as usize + row) * stride + (dx as usize) * 4;
                buf.copy_within(s_off..s_off + row_bytes, d_off);
            }
        } else {
            for row in 0..ch {
                let s_off = (sy as usize + row) * stride + (sx as usize) * 4;
                let d_off = (dy as usize + row) * stride + (dx as usize) * 4;
                buf.copy_within(s_off..s_off + row_bytes, d_off);
            }
        }
    }

    // 2. Apply DirtyTiles with cumulative decoded-byte cap & zero-copy full-width fast path
    let mut cumulative_decoded: usize = 0;
    for tile in &update.tiles {
        if tile.x >= w || tile.y >= h || tile.w == 0 || tile.h == 0 {
            continue;
        }
        if tile.w > MAX_NATIVE_FB_WIDTH || tile.h > MAX_NATIVE_FB_HEIGHT {
            return Err(format!("DirtyTile dimensions {}x{} exceed max", tile.w, tile.h));
        }
        let expected_tile_bytes = (tile.w as usize)
            .checked_mul(tile.h as usize)
            .and_then(|p| p.checked_mul(4))
            .ok_or_else(|| "DirtyTile dimensions overflow".to_string())?;
        if expected_tile_bytes > 64 * 1024 * 1024 {
            return Err("DirtyTile exceeds 64 MB uncompressed safety cap".into());
        }
        cumulative_decoded = cumulative_decoded.saturating_add(expected_tile_bytes);
        if cumulative_decoded > MAX_NATIVE_DECODED_BYTES_PER_FRAME {
            return Err("FrameUpdate cumulative decoded tile bytes exceeded 128 MB cap".into());
        }

        let copy_w = tile.w.min(w - tile.x) as usize;
        let copy_h = tile.h.min(h - tile.y) as usize;
        let full_width_direct = tile.x == 0 && tile.w == w && copy_h == tile.h as usize;

        match tile.encoding {
            TileEncoding::RawRgba => {
                if tile.payload.len() < expected_tile_bytes {
                    continue;
                }
                let src = &tile.payload[..expected_tile_bytes];
                blit_tile_rgba(buf, stride, tile.x, tile.y, tile.w, copy_w, copy_h, src);
            }
            TileEncoding::Lz4Rgba => {
                if tile.payload.len() < 4 {
                    continue;
                }
                let declared = u32::from_le_bytes(tile.payload[0..4].try_into().unwrap()) as usize;
                if declared > expected_tile_bytes.saturating_add(64) {
                    return Err(format!(
                        "LZ4 tile declared {declared} bytes > expected {expected_tile_bytes}"
                    ));
                }
                if declared < expected_tile_bytes {
                    continue;
                }
                if full_width_direct && declared == expected_tile_bytes {
                    let dst_off = (tile.y as usize) * stride;
                    let dst_end = dst_off + expected_tile_bytes;
                    if dst_end <= buf.len() {
                        let written = lz4_flex::block::decompress_into(
                            &tile.payload[4..],
                            &mut buf[dst_off..dst_end],
                        )
                        .map_err(|e| format!("LZ4 tile decode failed: {e}"))?;
                        if written != expected_tile_bytes {
                            return Err(format!(
                                "LZ4 direct tile decoded {written} bytes != expected {expected_tile_bytes}"
                            ));
                        }
                        continue;
                    }
                }
                if scratch.tile_rgba.len() < declared {
                    scratch.tile_rgba.resize(declared, 0);
                }
                let written = lz4_flex::block::decompress_into(
                    &tile.payload[4..],
                    &mut scratch.tile_rgba[..declared],
                )
                .map_err(|e| format!("LZ4 tile decode failed: {e}"))?;
                if written < expected_tile_bytes {
                    return Err(format!(
                        "LZ4 tile decoded {written} bytes < expected {expected_tile_bytes}"
                    ));
                }
                blit_tile_rgba(
                    buf,
                    stride,
                    tile.x,
                    tile.y,
                    tile.w,
                    copy_w,
                    copy_h,
                    &scratch.tile_rgba[..expected_tile_bytes],
                );
            }
            TileEncoding::Jpeg => {
                let opts = DecoderOptions::default()
                    .jpeg_set_out_colorspace(ColorSpace::RGBA)
                    .set_max_width(tile.w as usize)
                    .set_max_height(tile.h as usize);
                let mut dec = JpegDecoder::new_with_options(ZCursor::new(&tile.payload), opts);
                dec.decode_headers()
                    .map_err(|e| format!("JPEG tile header decode failed: {e:?}"))?;
                let (iw, ih) = dec
                    .dimensions()
                    .ok_or_else(|| "JPEG tile missing dimensions".to_string())?;
                if iw != tile.w as usize || ih != tile.h as usize {
                    return Err(format!(
                        "JPEG tile dimension mismatch: decoded {iw}x{ih}, header {}x{}",
                        tile.w, tile.h
                    ));
                }
                if full_width_direct {
                    let dst_off = (tile.y as usize) * stride;
                    let dst_end = dst_off + expected_tile_bytes;
                    if dst_end <= buf.len() {
                        dec.decode_into(&mut buf[dst_off..dst_end])
                            .map_err(|e| format!("JPEG tile decode failed: {e:?}"))?;
                        continue;
                    }
                }
                if scratch.tile_rgba.len() < expected_tile_bytes {
                    scratch.tile_rgba.resize(expected_tile_bytes, 0);
                }
                dec.decode_into(&mut scratch.tile_rgba[..expected_tile_bytes])
                    .map_err(|e| format!("JPEG tile decode failed: {e:?}"))?;
                blit_tile_rgba(
                    buf,
                    stride,
                    tile.x,
                    tile.y,
                    tile.w,
                    copy_w,
                    copy_h,
                    &scratch.tile_rgba[..expected_tile_bytes],
                );
            }
        }
    }

    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn blit_tile_rgba(
    dst: &mut [u8],
    dst_stride: usize,
    tile_x: u32,
    tile_y: u32,
    tile_w: u32,
    copy_w: usize,
    copy_h: usize,
    src: &[u8],
) {
    let tile_stride = (tile_w as usize) * 4;
    let copy_bytes = copy_w * 4;
    for row in 0..copy_h {
        let s_off = row * tile_stride;
        let d_off = (tile_y as usize + row) * dst_stride + (tile_x as usize) * 4;
        if s_off + copy_bytes <= src.len() && d_off + copy_bytes <= dst.len() {
            dst[d_off..d_off + copy_bytes].copy_from_slice(&src[s_off..s_off + copy_bytes]);
        }
    }
}

/// Applies a decoded `NativeFrameUpdate` into a client RGBA8888 framebuffer (convenience wrapper).
pub fn apply_frame_update_to_rgba(
    buf: &mut Vec<u8>,
    cur_w: &mut u32,
    cur_h: &mut u32,
    update: &NativeFrameUpdate,
) -> Result<(), String> {
    let mut scratch = FrameDecodeScratch::default();
    apply_frame_update_to_rgba_with_scratch(buf, cur_w, cur_h, update, &mut scratch)
}

/// Decodes a single [`DirtyTile`] into a tightly-packed RGBA8888 buffer cropped to framebuffer
/// bounds `(fb_w × fb_h)`, enforcing the same DoS / LZ4 / JPEG-bomb caps as
/// [`apply_frame_update_to_rgba_with_scratch`]. Used by external mobile hardware video compositors
/// (`TileOverlaySinkSlot`) to upload crisp lossless RGB444 text refinement rectangles directly to
/// Metal/Vulkan textures without maintaining a full-screen CPU framebuffer.
pub fn decode_dirty_tile_to_rgba(
    tile: &DirtyTile,
    fb_w: u32,
    fb_h: u32,
    cumulative_decoded: &mut usize,
) -> Result<Option<(u32, u32, Vec<u8>)>, String> {
    if tile.x >= fb_w || tile.y >= fb_h || tile.w == 0 || tile.h == 0 {
        return Ok(None);
    }
    if tile.w > MAX_NATIVE_FB_WIDTH || tile.h > MAX_NATIVE_FB_HEIGHT {
        return Err(format!("DirtyTile dimensions {}x{} exceed max", tile.w, tile.h));
    }
    let expected_tile_bytes = (tile.w as usize)
        .checked_mul(tile.h as usize)
        .and_then(|p| p.checked_mul(4))
        .ok_or_else(|| "DirtyTile dimensions overflow".to_string())?;
    if expected_tile_bytes > 64 * 1024 * 1024 {
        return Err("DirtyTile exceeds 64 MB uncompressed safety cap".into());
    }
    *cumulative_decoded = cumulative_decoded.saturating_add(expected_tile_bytes);
    if *cumulative_decoded > MAX_NATIVE_DECODED_BYTES_PER_FRAME {
        return Err("FrameUpdate cumulative decoded tile bytes exceeded 128 MB cap".into());
    }

    let copy_w = tile.w.min(fb_w - tile.x) as usize;
    let copy_h = tile.h.min(fb_h - tile.y) as usize;
    if copy_w == 0 || copy_h == 0 {
        return Ok(None);
    }

    let full_rgba: Vec<u8> = match tile.encoding {
        TileEncoding::RawRgba => {
            if tile.payload.len() < expected_tile_bytes {
                return Ok(None);
            }
            tile.payload[..expected_tile_bytes].to_vec()
        }
        TileEncoding::Lz4Rgba => {
            if tile.payload.len() < 4 {
                return Ok(None);
            }
            let declared = u32::from_le_bytes(tile.payload[0..4].try_into().unwrap()) as usize;
            if declared > expected_tile_bytes.saturating_add(64) {
                return Err(format!(
                    "LZ4 tile declared {declared} bytes > expected {expected_tile_bytes}"
                ));
            }
            if declared < expected_tile_bytes {
                return Ok(None);
            }
            let mut decoded = vec![0u8; declared];
            let written = lz4_flex::block::decompress_into(&tile.payload[4..], &mut decoded)
                .map_err(|e| format!("LZ4 tile decode failed: {e}"))?;
            if written < expected_tile_bytes {
                return Err(format!(
                    "LZ4 tile decoded {written} bytes < expected {expected_tile_bytes}"
                ));
            }
            decoded.truncate(expected_tile_bytes);
            decoded
        }
        TileEncoding::Jpeg => {
            let opts = DecoderOptions::default()
                .jpeg_set_out_colorspace(ColorSpace::RGBA)
                .set_max_width(tile.w as usize)
                .set_max_height(tile.h as usize);
            let mut dec = JpegDecoder::new_with_options(ZCursor::new(&tile.payload), opts);
            dec.decode_headers()
                .map_err(|e| format!("JPEG tile header decode failed: {e:?}"))?;
            let (iw, ih) = dec
                .dimensions()
                .ok_or_else(|| "JPEG tile missing dimensions".to_string())?;
            if iw != tile.w as usize || ih != tile.h as usize {
                return Err(format!(
                    "JPEG tile dimension mismatch: decoded {iw}x{ih}, header {}x{}",
                    tile.w, tile.h
                ));
            }
            let mut decoded = vec![0u8; expected_tile_bytes];
            dec.decode_into(&mut decoded)
                .map_err(|e| format!("JPEG tile decode failed: {e:?}"))?;
            decoded
        }
    };

    if copy_w == tile.w as usize && copy_h == tile.h as usize {
        return Ok(Some((copy_w as u32, copy_h as u32, full_rgba)));
    }
    let tile_stride = (tile.w as usize) * 4;
    let copy_bytes = copy_w * 4;
    let mut cropped = Vec::with_capacity(copy_bytes * copy_h);
    for row in 0..copy_h {
        let off = row * tile_stride;
        cropped.extend_from_slice(&full_rgba[off..off + copy_bytes]);
    }
    Ok(Some((copy_w as u32, copy_h as u32, cropped)))
}

/// Strictly validates a filename for direct native file upload (blocks path traversal & reserved names).
pub fn sanitize_native_filename(raw: &str) -> Result<String, String> {
    if raw.ends_with('.') || raw.ends_with(' ') {
        return Err("Trailing dots or spaces are not permitted in Windows filenames.".into());
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 200 {
        return Err("Invalid filename length.".into());
    }
    if trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains("..")
        || trimmed.contains('\0')
        || trimmed.contains(':')
    {
        return Err("Filename contains disallowed path characters.".into());
    }
    let clean: String = trimmed
        .chars()
        .filter(|c| {
            !matches!(
                c,
                '<' | '>'
                    | '"'
                    | '|'
                    | '?'
                    | '*'
                    | '\u{061C}'
                    | '\u{200E}'
                    | '\u{200F}'
                    | '\u{202A}'..='\u{202E}'
                    | '\u{2066}'..='\u{2069}'
            ) && !c.is_control()
        })
        .collect();
    if clean.is_empty()
        || clean == "."
        || clean == ".."
        || clean.contains("..")
        || clean.ends_with('.')
        || clean.ends_with(' ')
    {
        return Err("Invalid filename.".into());
    }
    let stem_upper = clean
        .split('.')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_uppercase();
    if matches!(
        stem_upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "COM\u{00B9}"
            | "COM\u{00B2}"
            | "COM\u{00B3}"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
            | "LPT\u{00B9}"
            | "LPT\u{00B2}"
            | "LPT\u{00B3}"
    ) {
        return Err("Reserved Windows filename.".into());
    }
    Ok(clean)
}

/// Returns `true` when `tag` is one of Microsoft's Cloud Files reparse tags
/// (`IO_REPARSE_TAG_CLOUD`..`IO_REPARSE_TAG_CLOUD_F`, i.e., `(tag & 0xFFFF_0FFF) == 0x9000_001A`)
/// used by Windows 11 OneDrive Desktop/Downloads sync. All symlinks (`0xA000_000C`), NTFS
/// junctions (`0xA000_0003`), AppExecLinks (`0x8000_001B`), and unknown reparse tags return
/// `false` (fail-closed).
pub fn is_cloud_files_reparse_tag(tag: u32) -> bool {
    const IO_REPARSE_TAG_CLOUD_BASE: u32 = 0x9000_001A;
    const IO_REPARSE_TAG_CLOUD_VARIANT_MASK: u32 = 0xFFFF_0FFF;
    (tag & IO_REPARSE_TAG_CLOUD_VARIANT_MASK) == IO_REPARSE_TAG_CLOUD_BASE
}

#[cfg(target_os = "windows")]
fn query_windows_reparse_tag(path: &std::path::Path) -> std::io::Result<u32> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Storage::FileSystem::{FindClose, FindFirstFileW, WIN32_FIND_DATAW};
    use windows::core::PCWSTR;

    // Strip trailing separators on non-root directory paths so FindFirstFileW queries the
    // directory entry itself rather than failing with ERROR_FILE_NOT_FOUND.
    let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    while wide.len() > 3 && matches!(wide.last().copied(), Some(0x005C | 0x002F)) {
        wide.pop();
    }
    wide.push(0);

    let mut data = WIN32_FIND_DATAW::default();
    unsafe {
        let handle = FindFirstFileW(PCWSTR(wide.as_ptr()), &mut data)
            .map_err(|e| std::io::Error::other(format!("FindFirstFileW failed: {e}")))?;
        let _ = FindClose(handle);
    }
    Ok(data.dwReserved0)
}

/// Returns `Ok(true)` if `path` is a symlink, NTFS directory junction, or any non-Cloud-Files
/// reparse point. Returns `Ok(false)` for ordinary files/directories and Windows OneDrive Cloud
/// Files entries (`IO_REPARSE_TAG_CLOUD*`), and fails closed (`Err`) if the reparse tag cannot
/// be queried.
pub fn is_disallowed_reparse_path(path: &std::path::Path) -> Result<bool, String> {
    let meta = std::fs::symlink_metadata(path)
        .map_err(|e| format!("Failed inspecting path metadata: {e}"))?;
    if meta.file_type().is_symlink() {
        return Ok(true);
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;
        if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
            let tag = query_windows_reparse_tag(path)
                .map_err(|e| format!("Failed inspecting Windows reparse tag: {e}"))?;
            return Ok(!is_cloud_files_reparse_tag(tag));
        }
    }
    Ok(false)
}

/// Walks every existing directory component of `dir` (excluding the volume root such as `C:\`)
/// and fails closed if any component is a symlink, NTFS junction, or non-Cloud-Files reparse
/// point. Prevents junction-redirection attacks before `std::fs::canonicalize` is ever called.
pub fn validate_dir_chain_no_disallowed_reparse(dir: &std::path::Path) -> Result<(), String> {
    let abs = std::path::absolute(dir).unwrap_or_else(|_| dir.to_path_buf());
    let mut cur = std::path::PathBuf::new();
    for comp in abs.components() {
        cur.push(comp);
        if matches!(
            comp,
            std::path::Component::Prefix(_) | std::path::Component::RootDir
        ) {
            continue;
        }
        match std::fs::symlink_metadata(&cur) {
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                // Component does not exist yet (e.g., `VersyxDesk Transfers` prior to `create_dir_all`)
                continue;
            }
            Err(e) => {
                return Err(format!(
                    "Failed inspecting transfer directory component '{}': {e}",
                    cur.display()
                ));
            }
        }
        if is_disallowed_reparse_path(&cur)? {
            return Err(format!(
                "Refusing to traverse symlink or NTFS junction in transfer directory path: {}",
                cur.display()
            ));
        }
    }
    Ok(())
}

/// Validates an **already-opened** regular file handle against `canon_dir` without any
/// stat-then-open TOCTOU window:
/// - On Windows, inspects `FileAttributeTagInfo` on the live `HANDLE` (rejecting directories,
///   symlinks, junctions, and non-Cloud-Files reparse points) and verifies
///   `GetFinalPathNameByHandleW` resides directly inside `canon_dir`.
/// - On non-Windows, verifies `file.metadata()?.is_file()`.
pub fn validate_opened_regular_file_in_dir(
    file: &std::fs::File,
    canon_dir: &std::path::Path,
) -> Result<std::path::PathBuf, String> {
    let meta = file
        .metadata()
        .map_err(|e| format!("Failed reading opened file metadata: {e}"))?;
    if !meta.is_file() {
        return Err("Opened transfer target is not a regular file.".into());
    }
    #[cfg(target_os = "windows")]
    {
        use std::ffi::OsString;
        use std::os::windows::ffi::OsStringExt;
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::Foundation::HANDLE;
        use windows::Win32::Storage::FileSystem::{
            FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_TAG_INFO,
            FILE_NAME_NORMALIZED, FileAttributeTagInfo, GETFINALPATHNAMEBYHANDLE_FLAGS,
            GetFileInformationByHandleEx, GetFinalPathNameByHandleW, VOLUME_NAME_DOS,
        };

        let raw_handle = HANDLE(file.as_raw_handle());
        let mut tag_info = FILE_ATTRIBUTE_TAG_INFO::default();
        unsafe {
            GetFileInformationByHandleEx(
                raw_handle,
                FileAttributeTagInfo,
                &mut tag_info as *mut FILE_ATTRIBUTE_TAG_INFO as *mut core::ffi::c_void,
                core::mem::size_of::<FILE_ATTRIBUTE_TAG_INFO>() as u32,
            )
            .map_err(|e| format!("Failed verifying opened file attributes: {e}"))?;
        }
        if (tag_info.FileAttributes & FILE_ATTRIBUTE_DIRECTORY.0) != 0 {
            return Err("Opened transfer target is a directory.".into());
        }
        if (tag_info.FileAttributes & FILE_ATTRIBUTE_REPARSE_POINT.0) != 0
            && !is_cloud_files_reparse_tag(tag_info.ReparseTag)
        {
            return Err("Refusing to read symlink, junction, or disallowed reparse point.".into());
        }

        let flags = GETFINALPATHNAMEBYHANDLE_FLAGS(FILE_NAME_NORMALIZED.0 | VOLUME_NAME_DOS.0);
        let needed = unsafe { GetFinalPathNameByHandleW(raw_handle, &mut [], flags) };
        if needed == 0 {
            return Err("Failed resolving final handle path.".into());
        }
        let mut buf = vec![0u16; needed as usize + 1];
        let written = unsafe { GetFinalPathNameByHandleW(raw_handle, &mut buf, flags) };
        if written == 0 || (written as usize) >= buf.len() {
            return Err("Failed reading final handle path.".into());
        }
        let final_path = std::path::PathBuf::from(OsString::from_wide(&buf[..written as usize]));
        let canon_dir_str = canon_dir.to_string_lossy().to_ascii_lowercase();
        let parent_str = final_path
            .parent()
            .map(|p| p.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        if parent_str != canon_dir_str {
            return Err("Opened file path escapes configured transfers directory.".into());
        }
        Ok(final_path)
    }
    #[cfg(not(target_os = "windows"))]
    {
        Ok(canon_dir.to_path_buf())
    }
}

/// Moves `part_path` to `target` without ever overwriting an existing destination file.
/// On Windows, uses `MoveFileExW(MOVEFILE_WRITE_THROUGH)` without `MOVEFILE_REPLACE_EXISTING`
/// so collisions fail atomically with `AlreadyExists`.
pub fn move_file_no_replace(
    part_path: &std::path::Path,
    target: &std::path::Path,
) -> std::io::Result<()> {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, ERROR_FILE_EXISTS};
        use windows::Win32::Storage::FileSystem::{MOVEFILE_WRITE_THROUGH, MoveFileExW};
        use windows::core::PCWSTR;

        let src_wide: Vec<u16> = part_path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let dst_wide: Vec<u16> = target
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        unsafe {
            match MoveFileExW(
                PCWSTR(src_wide.as_ptr()),
                PCWSTR(dst_wide.as_ptr()),
                MOVEFILE_WRITE_THROUGH,
            ) {
                Ok(()) => Ok(()),
                Err(e) => {
                    let code = e.code().0 as u32 & 0xFFFF;
                    if code == ERROR_ALREADY_EXISTS.0 || code == ERROR_FILE_EXISTS.0 {
                        Err(std::io::Error::new(
                            std::io::ErrorKind::AlreadyExists,
                            "Destination file already exists",
                        ))
                    } else {
                        Err(std::io::Error::other(format!("MoveFileExW failed: {e}")))
                    }
                }
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        if target.exists() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                "Destination file already exists",
            ));
        }
        std::fs::rename(part_path, target)
    }
}

/// Sweeps orphaned temporary transfer files matching `prefix` and `suffix` older than `max_age`
/// directly inside `dir` (non-recursive, skipping symlinks/junctions). Safe to call on startup off
/// the UI thread.
pub fn cleanup_stale_files_with_affix(
    dir: &std::path::Path,
    prefix: &str,
    suffix: &str,
    max_age: std::time::Duration,
) -> usize {
    if prefix.is_empty() || suffix.is_empty() {
        return 0;
    }
    if !dir.exists() || validate_dir_chain_no_disallowed_reparse(dir).is_err() {
        return 0;
    }
    let Ok(canon_dir) = std::fs::canonicalize(dir) else {
        return 0;
    };
    let Ok(entries) = std::fs::read_dir(&canon_dir) else {
        return 0;
    };
    let now = std::time::SystemTime::now();
    let mut removed = 0usize;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if !name.starts_with(prefix) || !name.ends_with(suffix) {
            continue;
        }
        let path = entry.path();
        if is_disallowed_reparse_path(&path).unwrap_or(true) {
            continue;
        }
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let stale = meta
            .modified()
            .ok()
            .and_then(|m| now.duration_since(m).ok())
            .is_some_and(|age| age >= max_age);
        if stale && std::fs::remove_file(&path).is_ok() {
            removed += 1;
        }
    }
    removed
}

/// Sweeps orphaned `.vxd-part-*.tmp` partial transfer files older than `max_age` directly inside
/// `dir` (non-recursive, skipping symlinks/junctions). Safe to call on startup off the UI thread.
pub fn cleanup_stale_part_files(
    dir: &std::path::Path,
    prefix: &str,
    max_age: std::time::Duration,
) -> usize {
    cleanup_stale_files_with_affix(dir, prefix, ".tmp", max_age)
}

/// Fail-closed validator for a single Windows file or folder path component used in
/// Remote File Browser operations and recursive relative paths.
///
/// Unlike legacy `sanitize_native_filename` (which strips `< > " | ? *` for flat uploads), this
/// helper NEVER silently rewrites characters or trims spaces so `Delete` / `Rename` / `CreateDir`
/// / recursive sync can never alias onto an unintended file or collide with a sibling name.
pub fn validate_strict_windows_segment(raw: &str) -> Result<String, String> {
    if raw.is_empty() || raw.len() > 200 {
        return Err("Invalid path segment length.".into());
    }
    if raw.starts_with(' ') || raw.ends_with(' ') || raw.ends_with('.') {
        return Err("Leading/trailing spaces or trailing dots are not permitted in path segments.".into());
    }
    if raw.chars().any(|c| {
        matches!(
            c,
            '<' | '>'
                | '"'
                | '|'
                | '?'
                | '*'
                | '/'
                | '\\'
                | ':'
                | '\0'
                | '\u{061C}'
                | '\u{200E}'
                | '\u{200F}'
                | '\u{202A}'..='\u{202E}'
                | '\u{2066}'..='\u{2069}'
        ) || c.is_control()
    }) {
        return Err("Path segment contains disallowed Windows or control characters.".into());
    }
    let clean = sanitize_native_filename(raw)?;
    if clean != raw {
        return Err("Path segment failed strict validation.".into());
    }
    Ok(clean)
}

/// Validates a multi-segment forward-slash relative path for recursive folder transfers
/// (`1..=MAX_RELATIVE_PATH_DEPTH` segments, every segment validated strictly via
/// `validate_strict_windows_segment`, blocking `..`, `.`, drive letters, colons, backslashes,
/// wildcards, leading/trailing spaces, control/BiDi chars, and reserved Windows device names).
pub fn sanitize_native_relative_path(raw: &str) -> Result<Vec<String>, String> {
    if raw.is_empty() || raw.len() > MAX_RELATIVE_PATH_BYTES {
        return Err("Invalid relative path length.".into());
    }
    if raw.contains('\\') || raw.contains('\0') || raw.contains(':') {
        return Err("Relative path contains disallowed separators or drive prefix.".into());
    }
    if raw.starts_with('/') || raw.ends_with('/') {
        return Err("Relative path must not start or end with '/'.".into());
    }
    let mut segments: Vec<String> = Vec::new();
    for seg in raw.split('/') {
        if segments.len() >= MAX_RELATIVE_PATH_DEPTH {
            return Err(format!(
                "Relative folder path exceeds maximum depth of {MAX_RELATIVE_PATH_DEPTH}."
            ));
        }
        let clean = validate_strict_windows_segment(seg)?;
        segments.push(clean);
    }
    if segments.is_empty() {
        return Err("Relative path cannot be empty.".into());
    }
    let joined_len: usize = segments.iter().map(|s| s.len()).sum::<usize>() + segments.len() - 1;
    if joined_len > MAX_RELATIVE_PATH_BYTES {
        return Err("Normalized relative path exceeds maximum length.".into());
    }
    Ok(segments)
}

/// Validates and normalizes a Windows absolute path for opt-in Remote File Browser operations.
/// Strictly blocks UNC paths (`\\server\share`), device namespaces (`\\.\`, `\\?\`), relative
/// paths, `..` traversal components, wildcards (`< > " | ? *`), leading/trailing whitespace,
/// control characters, and BiDi overrides without silent character stripping.
pub fn sanitize_remote_browse_path(raw: &str) -> Result<String, String> {
    if raw.is_empty() || raw.chars().count() > MAX_REMOTE_BROWSE_PATH_CHARS {
        return Err("Invalid remote directory path length.".into());
    }
    if raw.starts_with(' ') || raw.ends_with(' ') || raw.ends_with('.') {
        return Err("Remote path must not have leading/trailing spaces or trailing dots.".into());
    }
    if raw.chars().any(|c| {
        c.is_control()
            || matches!(
                c,
                '\u{061C}'
                    | '\u{200E}'
                    | '\u{200F}'
                    | '\u{202A}'..='\u{202E}'
                    | '\u{2066}'..='\u{2069}'
            )
    }) {
        return Err("Remote directory path contains disallowed control or BiDi characters.".into());
    }
    if raw.starts_with(r"\\") || raw.starts_with("//") {
        return Err("UNC and Windows device paths are not permitted in Remote File Browser.".into());
    }
    let bytes = raw.as_bytes();
    if bytes.len() < 2 || !bytes[0].is_ascii_alphabetic() || bytes[1] != b':' {
        return Err("Remote directory path must begin with a Windows drive letter (e.g. C:\\).".into());
    }
    let drive = (bytes[0] as char).to_ascii_uppercase();
    let rest = &raw[2..];
    if !rest.is_empty() && !rest.starts_with('\\') && !rest.starts_with('/') {
        return Err("Drive-relative Windows paths (e.g. C:foo) are not permitted.".into());
    }
    let mut normalized = format!("{drive}:\\");
    let tail = rest.trim_start_matches(['\\', '/']);
    let mut clean_parts: Vec<String> = Vec::new();
    if !tail.is_empty() {
        for part in tail.split(['\\', '/']) {
            if part.is_empty() {
                continue;
            }
            if part == "." || part == ".." {
                return Err("Relative path traversal ('.' or '..') is not permitted.".into());
            }
            let clean = validate_strict_windows_segment(part)?;
            clean_parts.push(clean);
        }
    }
    if !clean_parts.is_empty() {
        normalized.push_str(&clean_parts.join("\\"));
    }
    if normalized.chars().count() > MAX_REMOTE_BROWSE_PATH_CHARS {
        return Err("Normalized remote directory path exceeds maximum length.".into());
    }
    Ok(normalized)
}

/// Rounds a byte length down to the largest `FILE_CHUNK_SIZE` (`256 KiB`) boundary for clean
/// chunk-aligned resumable transfer offsets.
pub fn align_resume_offset(byte_len: u64) -> u64 {
    let chunk = FILE_CHUNK_SIZE as u64;
    (byte_len / chunk) * chunk
}

/// Computes a deterministic 64-hex resume key for a client->host upload.
pub fn compute_upload_resume_key(
    remote_scope: &str,
    relative_path: &str,
    total_bytes: u64,
    file_sha256: &str,
) -> String {
    let mut h = IncrementalSha256::new();
    h.update(b"VXD-RESUME-UP-V1\0");
    h.update(remote_scope.to_ascii_lowercase().as_bytes());
    h.update(b"\0");
    h.update(relative_path.to_ascii_lowercase().as_bytes());
    h.update(b"\0");
    h.update(&total_bytes.to_be_bytes());
    h.update(b"\0");
    h.update(file_sha256.to_ascii_lowercase().as_bytes());
    h.finalize_hex()
}

/// Computes a deterministic 64-hex resume key for a host->client download.
pub fn compute_download_resume_key(
    remote_scope: &str,
    relative_path: &str,
    total_bytes: u64,
    modified_ms: i64,
) -> String {
    let mut h = IncrementalSha256::new();
    h.update(b"VXD-RESUME-DN-V1\0");
    h.update(remote_scope.to_ascii_lowercase().as_bytes());
    h.update(b"\0");
    h.update(relative_path.to_ascii_lowercase().as_bytes());
    h.update(b"\0");
    h.update(&total_bytes.to_be_bytes());
    h.update(b"\0");
    h.update(&modified_ms.to_be_bytes());
    h.finalize_hex()
}

/// Formats the deterministic staging filename `.vxd-resume-<32hex>.part` from a validated hex key.
pub fn resume_part_filename(resume_key: &str) -> Result<String, String> {
    let Some(clean) = sanitize_resume_key(Some(resume_key.to_string()))? else {
        return Err("Empty resume key.".into());
    };
    Ok(format!(
        "{RESUME_PART_FILE_PREFIX}{}{RESUME_PART_FILE_SUFFIX}",
        &clean[..32]
    ))
}

/// Returns `true` if `name` starts with a reserved VersyxDesk transfer staging prefix
/// (`.vxd-part-` or `.vxd-resume-`), matched ASCII case-insensitively to prevent Windows NTFS
/// case-variant bypasses.
pub fn is_reserved_transfer_temp_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.starts_with(".vxd-part-") || lower.starts_with(RESUME_PART_FILE_PREFIX)
}

/// Validates an **already-opened** regular file handle residing at or below `canon_base_dir`
/// (supporting recursive folder subdirectories) without any stat-then-open TOCTOU window.
pub fn validate_opened_regular_file_under_base_dir(
    file: &std::fs::File,
    canon_base_dir: &std::path::Path,
) -> Result<std::path::PathBuf, String> {
    let meta = file
        .metadata()
        .map_err(|e| format!("Failed reading opened file metadata: {e}"))?;
    if !meta.is_file() {
        return Err("Opened transfer target is not a regular file.".into());
    }
    #[cfg(target_os = "windows")]
    {
        use std::ffi::OsString;
        use std::os::windows::ffi::OsStringExt;
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::Foundation::HANDLE;
        use windows::Win32::Storage::FileSystem::{
            FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_TAG_INFO,
            FILE_NAME_NORMALIZED, FileAttributeTagInfo, GETFINALPATHNAMEBYHANDLE_FLAGS,
            GetFileInformationByHandleEx, GetFinalPathNameByHandleW, VOLUME_NAME_DOS,
        };

        let raw_handle = HANDLE(file.as_raw_handle());
        let mut tag_info = FILE_ATTRIBUTE_TAG_INFO::default();
        unsafe {
            GetFileInformationByHandleEx(
                raw_handle,
                FileAttributeTagInfo,
                &mut tag_info as *mut FILE_ATTRIBUTE_TAG_INFO as *mut core::ffi::c_void,
                core::mem::size_of::<FILE_ATTRIBUTE_TAG_INFO>() as u32,
            )
            .map_err(|e| format!("Failed verifying opened file attributes: {e}"))?;
        }
        if (tag_info.FileAttributes & FILE_ATTRIBUTE_DIRECTORY.0) != 0 {
            return Err("Opened transfer target is a directory.".into());
        }
        if (tag_info.FileAttributes & FILE_ATTRIBUTE_REPARSE_POINT.0) != 0
            && !is_cloud_files_reparse_tag(tag_info.ReparseTag)
        {
            return Err("Refusing to read symlink, junction, or disallowed reparse point.".into());
        }

        const MAX_WIN32_FINAL_PATH_UTF16: u32 = 32_768 + 64;
        let flags = GETFINALPATHNAMEBYHANDLE_FLAGS(FILE_NAME_NORMALIZED.0 | VOLUME_NAME_DOS.0);
        let needed = unsafe { GetFinalPathNameByHandleW(raw_handle, &mut [], flags) };
        if needed == 0 || needed > MAX_WIN32_FINAL_PATH_UTF16 {
            return Err("Failed resolving final handle path.".into());
        }
        let mut buf = vec![0u16; needed as usize + 1];
        let written = unsafe { GetFinalPathNameByHandleW(raw_handle, &mut buf, flags) };
        if written == 0 || (written as usize) >= buf.len() {
            return Err("Failed reading final handle path.".into());
        }
        let final_path = std::path::PathBuf::from(OsString::from_wide(&buf[..written as usize]));
        let base_str = canon_base_dir
            .to_string_lossy()
            .to_lowercase()
            .trim_end_matches('\\')
            .to_string();
        // Fail closed unless `canon_base_dir` is a valid verbatim Windows volume path (`\\?\x:` or `\\?\x:\...`).
        if !base_str.starts_with(r"\\?\")
            || base_str.len() < 6
            || !base_str.as_bytes()[4].is_ascii_alphabetic()
            || base_str.as_bytes()[5] != b':'
            || (base_str.len() > 6 && base_str.as_bytes()[6] != b'\\')
        {
            return Err("Invalid non-canonical base directory for opened file containment.".into());
        }
        let parent_str = final_path
            .parent()
            .map(|p| {
                p.to_string_lossy()
                    .to_lowercase()
                    .trim_end_matches('\\')
                    .to_string()
            })
            .unwrap_or_default();
        if !parent_str.starts_with(r"\\?\") {
            return Err("Opened file resolved to a non-local path.".into());
        }
        let inside = parent_str == base_str
            || parent_str.starts_with(&format!("{base_str}\\"));
        if !inside {
            return Err("Opened file path escapes target base directory.".into());
        }
        Ok(final_path)
    }
    #[cfg(not(target_os = "windows"))]
    {
        Ok(canon_base_dir.to_path_buf())
    }
}

#[cfg(test)]
mod m15_proto_tests {
    use super::*;

    #[test]
    fn m15_capability_defaults_and_token_permissions_are_fail_closed() {
        let legacy_client: ClientAuthPayload = serde_json::from_value(serde_json::json!({
            "hmacSha256": vec![1u8; 32],
            "clientNonce": vec![2u8; 32],
            "clientName": "Legacy",
            "preferredQuality": 80
        }))
        .expect("legacy ClientAuth");
        assert!(!legacy_client.remote_shell_capable);
        assert!(!legacy_client.file_browser_capable);

        let legacy_result: AuthResultPayload = serde_json::from_value(serde_json::json!({
            "ok": true,
            "message": "OK",
            "serverHmac": vec![3u8; 32]
        }))
        .expect("legacy AuthResult");
        assert!(!legacy_result.remote_shell_supported);
        assert!(!legacy_result.remote_shell_allowed);
        assert!(!legacy_result.file_browser_supported);
        assert!(!legacy_result.file_browser_allowed);

        // Legacy serialized TokenPermissions must fail closed (false) for shell & file browser.
        let legacy_perms: TokenPermissions = serde_json::from_value(serde_json::json!({
            "allowInput": true,
            "allowFiles": true
        }))
        .expect("legacy TokenPermissions");
        assert!(!legacy_perms.allow_remote_shell);
        assert!(!legacy_perms.allow_file_browser);

        assert!(TokenPermissions::owner().allow_remote_shell);
        assert!(TokenPermissions::owner().allow_file_browser);
        for role in [
            TokenRole::ViewOnly,
            TokenRole::SupportGuest,
            TokenRole::AiAgent,
            TokenRole::Custom,
        ] {
            let p = TokenPermissions::for_role(role);
            assert!(!p.allow_remote_shell, "role {role:?} must not allow remote shell");
            assert!(!p.allow_file_browser, "role {role:?} must not allow file browser");
        }
    }

    #[test]
    fn sanitize_native_relative_path_enforces_depth_reserved_names_and_traversal() {
        assert_eq!(
            sanitize_native_relative_path("ProjectA/src/main.rs").unwrap(),
            vec!["ProjectA", "src", "main.rs"]
        );
        assert!(sanitize_native_relative_path("").is_err());
        assert!(sanitize_native_relative_path("/leading/slash.txt").is_err());
        assert!(sanitize_native_relative_path("trailing/slash/").is_err());
        assert!(sanitize_native_relative_path("a/../b.txt").is_err());
        assert!(sanitize_native_relative_path(r"a\b.txt").is_err());
        assert!(sanitize_native_relative_path("C:/Windows/win.ini").is_err());
        assert!(sanitize_native_relative_path("folder/CON.txt").is_err());
        assert!(sanitize_native_relative_path("folder/NUL/a.txt").is_err());
        assert!(sanitize_native_relative_path("folder/sub..dir/a.txt").is_err());
        let too_deep = vec!["d"; MAX_RELATIVE_PATH_DEPTH + 1].join("/");
        assert!(sanitize_native_relative_path(&too_deep).is_err());
    }

    #[test]
    fn sanitize_remote_browse_path_blocks_unc_device_relative_and_traversal() {
        assert_eq!(sanitize_remote_browse_path("c:").unwrap(), r"C:\");
        assert_eq!(sanitize_remote_browse_path(r"d:\Projects\App\").unwrap(), r"D:\Projects\App");
        assert_eq!(sanitize_remote_browse_path("c:/Users/Demo/Docs").unwrap(), r"C:\Users\Demo\Docs");

        assert!(sanitize_remote_browse_path("").is_err());
        assert!(sanitize_remote_browse_path(r"\\server\share").is_err());
        assert!(sanitize_remote_browse_path(r"\\?\C:\Windows").is_err());
        assert!(sanitize_remote_browse_path(r"\\.\PhysicalDrive0").is_err());
        assert!(sanitize_remote_browse_path("C:relative\\path").is_err());
        assert!(sanitize_remote_browse_path(r"C:\Users\..\Windows").is_err());
        assert!(sanitize_remote_browse_path("C:\\Users\\Demo\u{202E}txt").is_err());
        assert!(sanitize_remote_browse_path(r"C:\Users\CON\file").is_err());
    }

    #[test]
    fn resume_key_alignment_and_incremental_prefix_hash_are_deterministic() {
        assert_eq!(align_resume_offset(0), 0);
        assert_eq!(align_resume_offset(FILE_CHUNK_SIZE as u64 - 1), 0);
        assert_eq!(align_resume_offset(FILE_CHUNK_SIZE as u64), FILE_CHUNK_SIZE as u64);
        assert_eq!(
            align_resume_offset(FILE_CHUNK_SIZE as u64 * 3 + 1234),
            FILE_CHUNK_SIZE as u64 * 3
        );

        let mut h = IncrementalSha256::new();
        h.update(b"prefix-data");
        let prefix = h.clone_finalize_hex();
        h.update(b"-tail-data");
        let full = h.finalize_hex();

        let mut h_prefix = IncrementalSha256::new();
        h_prefix.update(b"prefix-data");
        assert!(constant_time_hex_eq(&prefix, &h_prefix.finalize_hex()));

        let mut h_full = IncrementalSha256::new();
        h_full.update(b"prefix-data-tail-data");
        assert!(constant_time_hex_eq(&full, &h_full.finalize_hex()));

        let up_k1 = compute_upload_resume_key("transfers", "Folder/A.bin", 1024, &full);
        let up_k2 = compute_upload_resume_key("TRANSFERS", "folder/a.bin", 1024, &full);
        assert_eq!(up_k1, up_k2);
        assert_eq!(up_k1.len(), 64);
        let part_name = resume_part_filename(&up_k1).unwrap();
        assert!(part_name.starts_with(RESUME_PART_FILE_PREFIX));
        assert!(part_name.ends_with(RESUME_PART_FILE_SUFFIX));
        assert!(is_reserved_transfer_temp_name(&part_name));
        assert!(is_reserved_transfer_temp_name(&part_name.to_ascii_uppercase()));
        assert!(is_reserved_transfer_temp_name(".vxd-part-123.tmp"));
        assert!(is_reserved_transfer_temp_name(".VXD-PART-123.TMP"));
        assert!(!is_reserved_transfer_temp_name("report.pdf"));

        let dn_k = compute_download_resume_key("C:\\Users\\Demo", "Sub/B.bin", 2048, 1_700_000_000);
        assert_eq!(dn_k.len(), 64);
        assert_ne!(up_k1, dn_k);
    }

    #[tokio::test]
    async fn m15_wire_roundtrip_shell_file_browser_and_resumable_begin() {
        let valid_sha = "a".repeat(64);
        let valid_resume = "b".repeat(64);
        let msgs = vec![
            NativeMessage::ShellControl(ShellControlPayload::Open {
                shell_id: 1,
                kind: RemoteShellKind::PowerShell,
                cols: 100,
                rows: 30,
                initial_cwd: Some(r"C:\Users\Demo".into()),
            }),
            NativeMessage::ShellControl(ShellControlPayload::Resize {
                shell_id: 1,
                cols: 500, // clamped to SHELL_MAX_COLS
                rows: 2,   // clamped to SHELL_MIN_ROWS
            }),
            NativeMessage::ShellControl(ShellControlPayload::Close { shell_id: 1 }),
            NativeMessage::ShellInput(ShellIoPayload {
                shell_id: 1,
                data: b"Get-Date\r".to_vec(),
            }),
            NativeMessage::ShellOutput(ShellIoPayload {
                shell_id: 1,
                data: b"\x1b[32mOK\x1b[0m\r\n".to_vec(),
            }),
            NativeMessage::ShellEvent(ShellEventPayload::Opened {
                shell_id: 1,
                shell_kind: RemoteShellKind::PowerShell,
                shell_label: "PowerShell 7".into(),
                cwd: Some(r"C:\Users\Demo".into()),
            }),
            NativeMessage::ShellEvent(ShellEventPayload::Exited {
                shell_id: 1,
                exit_code: Some(0),
                reason: Some("Exited cleanly".into()),
            }),
            NativeMessage::ShellEvent(ShellEventPayload::PolicyChanged {
                allowed: false,
                message: Some("Disabled by host".into()),
            }),
            NativeMessage::FileBrowserRequest(FileBrowserRequestPayload {
                request_id: 7,
                op: FileBrowserOp::WalkFolder {
                    base_dir: Some(r"C:\Users\Demo\Projects".into()),
                    folder_name: "Alpha".into(),
                    cursor: 0,
                    max_entries: 128,
                },
            }),
            NativeMessage::FileBrowserResponse(FileBrowserResponsePayload {
                request_id: 7,
                ok: true,
                allowed: true,
                roots: vec![RemoteBrowseRoot {
                    label: "Desktop".into(),
                    path: r"C:\Users\Demo\Desktop".into(),
                    kind: RemoteBrowseRootKind::Desktop,
                }],
                current_path: Some(r"C:\Users\Demo\Projects".into()),
                parent_path: Some(r"C:\Users\Demo".into()),
                entries: vec![RemoteBrowseEntry {
                    name: "Alpha".into(),
                    is_dir: true,
                    size: 0,
                    modified_ms: 1_766_000_000_000,
                    readonly: false,
                    is_reparse: false,
                }],
                walk_files: vec![RemoteWalkFileEntry {
                    relative_path: "Alpha/src/main.rs".into(),
                    size: 4096,
                    modified_ms: 1_766_000_000_000,
                }],
                walk_empty_dirs: vec!["Alpha/empty".into()],
                walk_cursor: Some(0),
                next_cursor: None,
                total_walk_bytes: 4096,
                truncated: false,
                message: None,
                error: None,
            }),
            NativeMessage::FileTransferBegin(FileTransferBeginPayload {
                transfer_id: 99,
                direction: FileTransferDirection::Download,
                filename: "big.bin".into(),
                total_bytes: (FILE_CHUNK_SIZE * 4) as u64,
                sha256: None,
                relative_path: Some("Proj/sub/big.bin".into()),
                remote_dir: Some(r"C:\Users\Demo\Projects".into()),
                resume_key: Some(valid_resume.clone()),
                resume_offset: Some(FILE_CHUNK_SIZE as u64),
                resume_prefix_sha256: Some(valid_sha.clone()),
            }),
            NativeMessage::FileTransferEvent(FileTransferEventPayload {
                transfer_id: 99,
                direction: FileTransferDirection::Upload,
                phase: FileTransferPhase::Accepted,
                filename: "big.bin".into(),
                bytes_transferred: FILE_CHUNK_SIZE as u64,
                total_bytes: (FILE_CHUNK_SIZE * 4) as u64,
                sha256: None,
                saved_path: None,
                error: None,
                resume_offset: Some(FILE_CHUNK_SIZE as u64),
                resume_prefix_sha256: Some(valid_sha),
            }),
        ];

        let (mut writer, mut reader) = tokio::io::duplex(256 * 1024);
        let to_send = msgs.clone();
        tokio::spawn(async move {
            for m in &to_send {
                write_native_message(&mut writer, m).await.unwrap();
            }
        });

        let mut decoded = Vec::new();
        for _ in 0..msgs.len() {
            decoded.push(read_native_message(&mut reader).await.unwrap());
        }
        match &decoded[1] {
            NativeMessage::ShellControl(ShellControlPayload::Resize { cols, rows, .. }) => {
                assert_eq!(*cols, SHELL_MAX_COLS);
                assert_eq!(*rows, SHELL_MIN_ROWS);
            }
            other => panic!("expected clamped Resize, got {other:?}"),
        }
        assert!(matches!(
            &decoded[10],
            NativeMessage::FileTransferBegin(b)
                if b.relative_path.as_deref() == Some("Proj/sub/big.bin")
                    && b.resume_offset == Some(FILE_CHUNK_SIZE as u64)
        ));
        assert!(matches!(
            &decoded[11],
            NativeMessage::FileTransferEvent(e) if e.resume_offset == Some(FILE_CHUNK_SIZE as u64)
        ));

        // Reject invalid payloads
        assert!(encode_native_payload(&NativeMessage::ShellInput(ShellIoPayload {
            shell_id: 0,
            data: b"x".to_vec(),
        }))
        .is_err());
        assert!(encode_native_payload(&NativeMessage::ShellOutput(ShellIoPayload {
            shell_id: 1,
            data: vec![b'x'; MAX_SHELL_IO_BYTES + 1],
        }))
        .is_err());
        assert!(
            FileTransferBeginPayload {
                transfer_id: 1,
                direction: FileTransferDirection::Download,
                filename: "a.bin".into(),
                total_bytes: 1024,
                sha256: None,
                relative_path: Some("dir/wrong.bin".into()), // leaf mismatch!
                remote_dir: None,
                resume_key: None,
                resume_offset: None,
                resume_prefix_sha256: None,
            }
            .validated()
            .is_err()
        );
        assert!(
            FileTransferBeginPayload {
                transfer_id: 1,
                direction: FileTransferDirection::Download,
                filename: "a.bin".into(),
                total_bytes: 1024,
                sha256: None,
                relative_path: None,
                remote_dir: None,
                resume_key: None,
                resume_offset: Some(123), // unaligned!
                resume_prefix_sha256: Some("c".repeat(64)),
            }
            .validated()
            .is_err()
        );
        assert!(
            FileTransferBeginPayload {
                transfer_id: 1,
                direction: FileTransferDirection::Download,
                filename: "a.bin".into(),
                total_bytes: 1024,
                sha256: None,
                relative_path: None,
                remote_dir: None,
                resume_key: None,
                resume_offset: Some(FILE_CHUNK_SIZE as u64), // missing prefix hash!
                resume_prefix_sha256: None,
            }
            .validated()
            .is_err()
        );
        // resume_offset > total_bytes rejected, and orphan resume_prefix_sha256 rejected
        assert!(
            FileTransferBeginPayload {
                transfer_id: 1,
                direction: FileTransferDirection::Download,
                filename: "a.bin".into(),
                total_bytes: 1024,
                sha256: None,
                relative_path: None,
                remote_dir: None,
                resume_key: None,
                resume_offset: Some(FILE_CHUNK_SIZE as u64),
                resume_prefix_sha256: Some("c".repeat(64)),
            }
            .validated()
            .is_err()
        );
        assert!(
            FileTransferBeginPayload {
                transfer_id: 1,
                direction: FileTransferDirection::Download,
                filename: "a.bin".into(),
                total_bytes: 1024,
                sha256: None,
                relative_path: None,
                remote_dir: None,
                resume_key: None,
                resume_offset: None,
                resume_prefix_sha256: Some("c".repeat(64)),
            }
            .validated()
            .is_err()
        );
    }

    #[tokio::test]
    async fn m15_strict_segments_drive_roots_browser_ops_budget_and_wire_limits() {
        // 1. Strict segment validation rejects silent-strip wildcards & leading/trailing whitespace
        assert!(validate_strict_windows_segment("good-file_01.txt").is_ok());
        for bad in [
            "",
            " leading.txt",
            "trailing.txt ",
            "dot.",
            "wild*.txt",
            "q?.txt",
            "pipe|name",
            "quote\"name",
            "lt<gt>",
            "CON.txt",
            "a\u{202E}b.txt",
        ] {
            assert!(
                validate_strict_windows_segment(bad).is_err(),
                "expected strict rejection for {bad:?}"
            );
        }
        assert!(sanitize_remote_browse_path(r"C:\Temp\file?.txt").is_err());
        assert!(sanitize_remote_browse_path(r"C:\Temp\ notes").is_err());
        assert!(sanitize_remote_browse_path(r"C:\Temp\foo ").is_err());
        assert!(sanitize_native_relative_path("dir/a*b.txt").is_err());

        // 2. Drive roots rejected on Delete and Rename, allowed on ListDir
        assert!(
            FileBrowserRequestPayload {
                request_id: 1,
                op: FileBrowserOp::Delete {
                    path: r"C:\".into()
                }
            }
            .validated()
            .is_err()
        );
        assert!(
            FileBrowserRequestPayload {
                request_id: 1,
                op: FileBrowserOp::Rename {
                    path: "D:".into(),
                    new_name: "nope".into(),
                }
            }
            .validated()
            .is_err()
        );
        assert!(
            FileBrowserRequestPayload {
                request_id: 0,
                op: FileBrowserOp::ListRoots,
            }
            .validated()
            .is_err()
        );

        // 3. Round-trip every FileBrowserOp variant (`ListRoots` unit variant under flatten+tag!)
        let ops = vec![
            FileBrowserOp::ListRoots,
            FileBrowserOp::ListDir {
                path: r"C:\".into(),
            },
            FileBrowserOp::CreateDir {
                parent_path: r"C:\Users\Demo".into(),
                name: "NewFolder".into(),
            },
            FileBrowserOp::Rename {
                path: r"C:\Users\Demo\old.txt".into(),
                new_name: "new.txt".into(),
            },
            FileBrowserOp::Delete {
                path: r"C:\Users\Demo\new.txt".into(),
            },
        ];
        for (idx, op) in ops.into_iter().enumerate() {
            let msg = NativeMessage::FileBrowserRequest(FileBrowserRequestPayload {
                request_id: (idx + 1) as u64,
                op: op.clone(),
            });
            let (tag, payload) = encode_native_payload(&msg).expect("encode browser op");
            let decoded = decode_native_payload(tag, &payload).expect("decode browser op");
            assert!(matches!(decoded, NativeMessage::FileBrowserRequest(r) if r.op == op));
        }

        // 4. Legacy v2 FileTransferBegin / FileTransferEvent JSON omits all M15 optional fields
        let legacy_begin = serde_json::to_value(FileTransferBeginPayload {
            transfer_id: 5,
            direction: FileTransferDirection::Upload,
            filename: "demo.bin".into(),
            total_bytes: 1024,
            sha256: None,
            relative_path: None,
            remote_dir: None,
            resume_key: None,
            resume_offset: None,
            resume_prefix_sha256: None,
        })
        .unwrap();
        for key in [
            "relativePath",
            "remoteDir",
            "resumeKey",
            "resumeOffset",
            "resumePrefixSha256",
        ] {
            assert!(legacy_begin.get(key).is_none(), "unexpected field {key}");
        }
        let clean_ev = FileTransferEventPayload {
            transfer_id: 5,
            direction: FileTransferDirection::Download,
            phase: FileTransferPhase::Accepted,
            filename: "demo.bin".into(),
            bytes_transferred: 0,
            total_bytes: 1024,
            sha256: None,
            saved_path: None,
            error: None,
            resume_offset: Some(FILE_CHUNK_SIZE as u64), // > total_bytes!
            resume_prefix_sha256: Some("d".repeat(64)),
        }
        .sanitized();
        assert_eq!(clean_ev.resume_offset, None);
        assert_eq!(clean_ev.resume_prefix_sha256, None);

        // 5. FileBrowserResponsePayload::sanitized enforces 128 KiB byte budget & preserves multi-page cursor without rewinding
        // 4 x 120-byte segments (~497 B path <= 512 B, ~560 B JSON/entry -> ~143 KiB for 256 entries)
        let long_seg = "a".repeat(120);
        let big_walk_256: Vec<RemoteWalkFileEntry> = (0..256)
            .map(|i| RemoteWalkFileEntry {
                relative_path: format!(
                    "{long_seg}/{long_seg}/{long_seg}/{long_seg}/f{i:04}.bin"
                ),
                size: 4096,
                modified_ms: 1_700_000_000_000,
            })
            .collect();
        let resp = FileBrowserResponsePayload {
            request_id: 42,
            ok: true,
            allowed: true,
            walk_files: big_walk_256.clone(),
            walk_cursor: Some(0),
            next_cursor: Some(256),
            ..Default::default()
        }
        .sanitized();
        let encoded = serde_json::to_vec(&resp).unwrap();
        assert!(encoded.len() <= MAX_FILE_BROWSER_RESPONSE_BYTES);
        assert!(resp.truncated);
        assert!(
            resp.walk_files.len() < 256,
            "byte budget must actually trim 256 long-path entries below 128 KiB"
        );
        assert_eq!(resp.next_cursor, Some(resp.walk_files.len() as u32));

        // Final page starting at cursor=256 with `next_cursor: None` must advance to `256 + kept`, NEVER rewind < 256!
        let final_page = FileBrowserResponsePayload {
            request_id: 43,
            ok: true,
            allowed: true,
            walk_files: big_walk_256.clone(),
            walk_cursor: Some(256),
            next_cursor: None,
            ..Default::default()
        }
        .sanitized();
        assert!(final_page.truncated);
        assert!(final_page.walk_files.len() < 256);
        assert_eq!(
            final_page.next_cursor,
            Some(256 + final_page.walk_files.len() as u32)
        );

        // Fallback when `walk_cursor` is None and `next_cursor` is Some(512): derives start=256 and never rewinds.
        let fallback_page = FileBrowserResponsePayload {
            request_id: 44,
            ok: true,
            allowed: true,
            walk_files: big_walk_256,
            walk_cursor: None,
            next_cursor: Some(512),
            ..Default::default()
        }
        .sanitized();
        assert!(fallback_page.truncated);
        assert!(fallback_page.walk_files.len() < 256);
        assert_eq!(
            fallback_page.next_cursor,
            Some(256 + fallback_page.walk_files.len() as u32)
        );

        // Strict filename check when remote_dir is set + 0-byte upload rejects resume_offset > 0
        assert!(
            FileTransferBeginPayload {
                transfer_id: 1,
                direction: FileTransferDirection::Upload,
                filename: "secret*.txt".into(),
                total_bytes: 16,
                sha256: None,
                relative_path: None,
                remote_dir: Some(r"C:\Users\Demo".into()),
                resume_key: None,
                resume_offset: None,
                resume_prefix_sha256: None,
            }
            .validated()
            .is_err()
        );
        assert!(
            FileTransferBeginPayload {
                transfer_id: 1,
                direction: FileTransferDirection::Upload,
                filename: "empty.bin".into(),
                total_bytes: 0,
                sha256: None,
                relative_path: None,
                remote_dir: None,
                resume_key: None,
                resume_offset: Some(FILE_CHUNK_SIZE as u64),
                resume_prefix_sha256: Some("e".repeat(64)),
            }
            .validated()
            .is_err()
        );

        // 6. Wire decode rejects malformed ShellIo & oversized frames
        assert!(decode_native_payload(TAG_SHELL_INPUT, &[0, 0, 0, 1]).is_err());
        assert!(decode_native_payload(TAG_SHELL_INPUT, &[0, 0, 0, 0, b'x']).is_err());
        assert!(
            decode_native_payload(TAG_SHELL_OUTPUT, &vec![1u8; 4 + MAX_SHELL_IO_BYTES + 1])
                .is_err()
        );
        assert!(
            decode_native_payload(TAG_SHELL_CONTROL, &vec![b' '; MAX_SHELL_CONTROL_BYTES + 1])
                .is_err()
        );
        assert!(
            decode_native_payload(TAG_SHELL_EVENT, &vec![b' '; MAX_SHELL_EVENT_BYTES + 1])
                .is_err()
        );
        assert!(
            decode_native_payload(
                TAG_FILE_BROWSER_REQUEST,
                &vec![b' '; MAX_FILE_BROWSER_REQUEST_BYTES + 1]
            )
            .is_err()
        );
        assert!(
            decode_native_payload(
                TAG_FILE_BROWSER_RESPONSE,
                &vec![b' '; MAX_FILE_BROWSER_RESPONSE_BYTES + 1]
            )
            .is_err()
        );
    }

    #[test]
    fn cleanup_stale_resume_files_and_under_base_dir_containment() {
        let root = std::env::temp_dir().join(format!(
            "versyxdesk-m15-p1-containment-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let base = root.join("base");
        let nested = base.join("sub").join("deep");
        let sibling = root.join("base2");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::create_dir_all(&sibling).unwrap();

        let direct_file = base.join("a.txt");
        let nested_file = nested.join("b.txt");
        let sibling_file = sibling.join("c.txt");
        let stale_resume = base.join(format!("{RESUME_PART_FILE_PREFIX}0123456789abcdef0123456789abcdef{RESUME_PART_FILE_SUFFIX}"));
        std::fs::write(&direct_file, b"direct").unwrap();
        std::fs::write(&nested_file, b"nested").unwrap();
        std::fs::write(&sibling_file, b"sibling").unwrap();
        std::fs::write(&stale_resume, b"partial").unwrap();

        // Empty prefix/suffix never deletes anything
        assert_eq!(
            cleanup_stale_files_with_affix(&base, "", RESUME_PART_FILE_SUFFIX, std::time::Duration::ZERO),
            0
        );
        assert!(stale_resume.exists());
        assert_eq!(
            cleanup_stale_files_with_affix(
                &base,
                RESUME_PART_FILE_PREFIX,
                RESUME_PART_FILE_SUFFIX,
                std::time::Duration::ZERO
            ),
            1
        );
        assert!(!stale_resume.exists());
        assert!(direct_file.exists());

        let canon_base = std::fs::canonicalize(&base).unwrap();
        let f_direct = std::fs::File::open(&direct_file).unwrap();
        let f_nested = std::fs::File::open(&nested_file).unwrap();
        let f_sibling = std::fs::File::open(&sibling_file).unwrap();

        assert!(validate_opened_regular_file_under_base_dir(&f_direct, &canon_base).is_ok());
        assert!(validate_opened_regular_file_under_base_dir(&f_nested, &canon_base).is_ok());
        #[cfg(target_os = "windows")]
        {
            // Sibling prefix trap (`base` vs `base2`) and empty/non-verbatim bases MUST fail closed
            assert!(validate_opened_regular_file_under_base_dir(&f_sibling, &canon_base).is_err());
            assert!(
                validate_opened_regular_file_under_base_dir(&f_direct, std::path::Path::new(""))
                    .is_err()
            );
            assert!(
                validate_opened_regular_file_under_base_dir(&f_direct, std::path::Path::new(r"\"))
                    .is_err()
            );
            assert!(
                validate_opened_regular_file_under_base_dir(&f_direct, std::path::Path::new(r"C:\"))
                    .is_err()
            );
            // Canonical drive root (`\\?\C:\`) allows files on that volume
            let canon_root = std::fs::canonicalize(
                canon_base
                    .components()
                    .take(2)
                    .collect::<std::path::PathBuf>(),
            )
            .unwrap();
            assert!(validate_opened_regular_file_under_base_dir(&f_direct, &canon_root).is_ok());
        }

        drop(f_direct);
        drop(f_nested);
        drop(f_sibling);
        let _ = std::fs::remove_dir_all(&root);
    }
}

#[cfg(test)]
mod m25_proto_tests {
    use super::*;

    #[test]
    fn m25_capability_defaults_and_gamepad_token_permissions_are_fail_closed() {
        let legacy_client: ClientAuthPayload = serde_json::from_value(serde_json::json!({
            "hmacSha256": vec![1u8; 32],
            "clientNonce": vec![2u8; 32],
            "clientName": "Legacy",
            "preferredQuality": 80
        }))
        .expect("legacy ClientAuth");
        assert!(!legacy_client.touch_input_capable);
        assert!(!legacy_client.gamepad_capable);
        assert!(!legacy_client.mobile_abr_capable);

        let legacy_result: AuthResultPayload = serde_json::from_value(serde_json::json!({
            "ok": true,
            "message": "OK",
            "serverHmac": vec![3u8; 32]
        }))
        .expect("legacy AuthResult");
        assert!(!legacy_result.touch_input_supported);
        assert!(!legacy_result.gamepad_supported);
        assert!(!legacy_result.gamepad_allowed);
        assert!(!legacy_result.gamepad_driver_available);
        assert!(!legacy_result.mobile_abr_supported);

        let legacy_perms: TokenPermissions = serde_json::from_value(serde_json::json!({
            "allowInput": true
        }))
        .expect("legacy TokenPermissions");
        assert!(!legacy_perms.allow_gamepad);

        assert!(TokenPermissions::owner().allow_gamepad);
        for role in [
            TokenRole::ViewOnly,
            TokenRole::SupportGuest,
            TokenRole::AiAgent,
            TokenRole::Custom,
        ] {
            assert!(
                !TokenPermissions::for_role(role).allow_gamepad,
                "role {role:?} must never allow virtual gamepad"
            );
        }
    }

    #[tokio::test]
    async fn m25_touch_gamepad_and_status_wire_roundtrip_and_rejections() {
        let touch_msg = NativeMessage::TouchEvent(TouchEventPayload {
            monitor_index: 1,
            contacts: vec![
                TouchContact {
                    contact_id: 10,
                    phase: TouchPhase::Down,
                    flags: TOUCH_FLAG_PRIMARY | TOUCH_FLAG_CONFIDENCE | 0xF0, // upper bits masked
                    x: 960,
                    y: 540,
                    contact_width: 24,
                    contact_height: 28,
                    pressure: 768,
                },
                TouchContact {
                    contact_id: 11,
                    phase: TouchPhase::Move,
                    flags: TOUCH_FLAG_CONFIDENCE,
                    x: 99_999, // clamped to MAX_NATIVE_FB_WIDTH
                    y: -50,    // clamped to 0
                    contact_width: 900,  // clamped to 512
                    contact_height: 900, // clamped to 512
                    pressure: 9_999,     // clamped to 1024
                },
            ],
        });
        let gp_msg = NativeMessage::GamepadEvent(GamepadEventPayload {
            slot: 2,
            connected: true,
            buttons: 0xFFFF, // reserved bit 11 (0x0800) masked to 0xF7FF
            left_trigger: 200,
            right_trigger: 255,
            thumb_lx: -32768,
            thumb_ly: 32767,
            thumb_rx: 1234,
            thumb_ry: -5678,
            seq: 42,
        });
        let gp_unplug = NativeMessage::GamepadEvent(GamepadEventPayload {
            slot: 2,
            connected: false,
            buttons: 0x1234, // zeroed on disconnect
            left_trigger: 100,
            right_trigger: 100,
            thumb_lx: 500,
            thumb_ly: 500,
            thumb_rx: 500,
            thumb_ry: 500,
            seq: 43,
        });
        let gp_status = NativeMessage::GamepadStatus(GamepadStatusPayload {
            kind: GamepadStatusKind::Rumble,
            allowed: true,
            driver_state: GamepadDriverState::Ready,
            slot: Some(2),
            connected: true,
            active_slots_mask: 0xFF, // masked to 0x0F
            led_number: Some(2),
            large_motor: 180,
            small_motor: 90,
            code: None,
            message: Some("Rumble active\u{202E}\x07".into()),
        });

        let (mut writer, mut reader) = tokio::io::duplex(64 * 1024);
        let to_send = vec![touch_msg, gp_msg, gp_unplug, gp_status];
        tokio::spawn(async move {
            for m in &to_send {
                write_native_message(&mut writer, m).await.unwrap();
            }
        });

        match read_native_message(&mut reader).await.unwrap() {
            NativeMessage::TouchEvent(te) => {
                assert_eq!(te.monitor_index, 1);
                assert_eq!(te.contacts.len(), 2);
                assert_eq!(te.contacts[0].flags, TOUCH_FLAG_PRIMARY | TOUCH_FLAG_CONFIDENCE);
                assert!(te.contacts[0].is_primary());
                assert_eq!(te.contacts[1].x, MAX_NATIVE_FB_WIDTH as i32);
                assert_eq!(te.contacts[1].y, 0);
                assert_eq!(te.contacts[1].contact_width, TOUCH_CONTACT_MAX_DIM);
                assert_eq!(te.contacts[1].pressure, TOUCH_PRESSURE_MAX);
            }
            other => panic!("expected TouchEvent, got {other:?}"),
        }
        match read_native_message(&mut reader).await.unwrap() {
            NativeMessage::GamepadEvent(ge) => {
                assert_eq!(ge.slot, 2);
                assert!(ge.connected);
                assert_eq!(ge.buttons, GAMEPAD_BUTTONS_VALID_MASK);
                assert_eq!(ge.left_trigger, 200);
                assert_eq!(ge.right_trigger, 255);
                assert_eq!(ge.thumb_lx, -32768);
                assert_eq!(ge.thumb_ly, 32767);
                assert_eq!(ge.seq, 42);
            }
            other => panic!("expected GamepadEvent, got {other:?}"),
        }
        match read_native_message(&mut reader).await.unwrap() {
            NativeMessage::GamepadEvent(ge) => {
                assert!(!ge.connected);
                assert_eq!(ge.buttons, 0);
                assert_eq!(ge.left_trigger, 0);
                assert_eq!(ge.thumb_lx, 0);
                assert_eq!(ge.seq, 43);
            }
            other => panic!("expected unplug GamepadEvent, got {other:?}"),
        }
        match read_native_message(&mut reader).await.unwrap() {
            NativeMessage::GamepadStatus(gs) => {
                assert_eq!(gs.kind, GamepadStatusKind::Rumble);
                assert_eq!(gs.active_slots_mask, 0x0F);
                assert_eq!(gs.large_motor, 180);
                assert_eq!(gs.small_motor, 90);
                assert_eq!(gs.message.as_deref(), Some("Rumble active"));
            }
            other => panic!("expected GamepadStatus, got {other:?}"),
        }

        // Strict decode & validation rejections
        assert!(
            TouchEventPayload {
                monitor_index: 0,
                contacts: vec![],
            }
            .validated()
            .is_err()
        );
        // Duplicate contact_id in the same frame rejected
        let c = TouchContact {
            contact_id: 7,
            phase: TouchPhase::Move,
            flags: 0,
            x: 10,
            y: 10,
            contact_width: 4,
            contact_height: 4,
            pressure: 512,
        };
        assert!(
            TouchEventPayload {
                monitor_index: 0,
                contacts: vec![c, c],
            }
            .validated()
            .is_err()
        );
        // > 10 contacts rejected
        let too_many: Vec<TouchContact> = (0..=MAX_TOUCH_CONTACTS_PER_EVENT as u32)
            .map(|id| TouchContact {
                contact_id: id,
                ..c
            })
            .collect();
        assert!(
            TouchEventPayload {
                monitor_index: 0,
                contacts: too_many,
            }
            .validated()
            .is_err()
        );
        // Malformed wire frames rejected
        assert!(decode_native_payload(TAG_TOUCH_EVENT, &[0, 0, 0, 0, 0]).is_err());
        assert!(
            decode_native_payload(
                TAG_TOUCH_EVENT,
                &vec![0u8; MAX_TOUCH_EVENT_PAYLOAD_BYTES + 1]
            )
            .is_err()
        );
        assert!(
            decode_native_payload(TAG_GAMEPAD_EVENT, &[0u8; GAMEPAD_EVENT_PAYLOAD_BYTES - 1])
                .is_err()
        );
        let mut bad_slot = [0u8; GAMEPAD_EVENT_PAYLOAD_BYTES];
        bad_slot[0] = MAX_GAMEPAD_SLOTS;
        assert!(decode_native_payload(TAG_GAMEPAD_EVENT, &bad_slot).is_err());
        assert!(
            decode_native_payload(TAG_GAMEPAD_STATUS, &vec![b' '; MAX_GAMEPAD_STATUS_BYTES + 1])
                .is_err()
        );
        // Oversized status message trims safely under 512 B wire cap
        let huge_status = GamepadStatusPayload {
            kind: GamepadStatusKind::Error,
            code: Some(GamepadErrorCode::DriverMissing),
            message: Some("\u{65E5}".repeat(300)),
            ..Default::default()
        }
        .sanitized();
        assert!(serde_json::to_vec(&huge_status).unwrap().len() <= MAX_GAMEPAD_STATUS_BYTES);
    }

    #[test]
    fn m25_cellular_video_config_preserves_desktop_byte_parity_and_clamps_bounds() {
        // Desktop default omits all M25 cellular keys for exact v0.1.17+ wire parity
        let desktop_json = serde_json::to_value(VideoCodecConfigPayload::default()).unwrap();
        for key in [
            "minBitrateKbps",
            "maxFps",
            "keyframeIntervalSecs",
            "lowBandwidthProfile",
        ] {
            assert!(desktop_json.get(key).is_none(), "desktop JSON must omit {key}");
        }
        let desktop_cfg = VideoCodecConfigPayload::default();
        assert_eq!(desktop_cfg.effective_min_bitrate_kbps(), VIDEO_MIN_BITRATE_KBPS);
        assert_eq!(
            desktop_cfg.effective_max_bitrate_kbps(),
            VIDEO_DEFAULT_AUTO_MAX_BITRATE_KBPS
        );
        assert_eq!(
            desktop_cfg.effective_keyframe_interval_secs(),
            VIDEO_DEFAULT_KEYFRAME_INTERVAL_SECS
        );

        // Cellular low-bandwidth profile defaults & clamps cleanly within 256 B wire cap
        let cellular = VideoCodecConfigPayload {
            mode: VideoCodecMode::Auto,
            max_bitrate_kbps: 0,
            lossless_text_refinement: true,
            hdr_tone_map: HdrToneMapOperator::Aces,
            min_bitrate_kbps: 0,
            max_fps: 30,
            keyframe_interval_secs: 0,
            low_bandwidth_profile: true,
        }
        .sanitized();
        assert_eq!(
            cellular.effective_min_bitrate_kbps(),
            VIDEO_CELLULAR_MIN_BITRATE_KBPS
        );
        assert_eq!(
            cellular.effective_max_bitrate_kbps(),
            VIDEO_CELLULAR_DEFAULT_MAX_BITRATE_KBPS
        );
        assert_eq!(cellular.effective_keyframe_interval_secs(), 4);
        assert_eq!(cellular.max_fps, 30);

        // Worst-case full mobile config fits comfortably under MAX_VIDEO_CODEC_CONFIG_BYTES (256 B)
        let worst = VideoCodecConfigPayload {
            mode: VideoCodecMode::Hevc,
            max_bitrate_kbps: 999_999,
            lossless_text_refinement: false,
            hdr_tone_map: HdrToneMapOperator::Reinhard,
            min_bitrate_kbps: 100,      // clamped up to 300
            max_fps: 5,                 // clamped up to 10
            keyframe_interval_secs: 99, // clamped down to 10
            low_bandwidth_profile: true,
        }
        .sanitized();
        assert_eq!(worst.max_bitrate_kbps, VIDEO_MAX_BITRATE_KBPS);
        assert_eq!(worst.min_bitrate_kbps, VIDEO_CELLULAR_MIN_BITRATE_KBPS);
        assert_eq!(worst.max_fps, VIDEO_MIN_FPS_CAP);
        assert_eq!(worst.keyframe_interval_secs, VIDEO_MAX_KEYFRAME_INTERVAL_SECS);
        let (_, wire) = encode_native_payload(&NativeMessage::VideoCodecConfig(worst))
            .expect("encode worst cellular VideoCodecConfig");
        assert!(wire.len() <= MAX_VIDEO_CODEC_CONFIG_BYTES);

        // Explicit min > max clamps min down to effective max
        let inverted = VideoCodecConfigPayload {
            max_bitrate_kbps: 800,
            min_bitrate_kbps: 2_000,
            low_bandwidth_profile: true,
            ..Default::default()
        }
        .sanitized();
        assert_eq!(inverted.max_bitrate_kbps, 800);
        assert_eq!(inverted.min_bitrate_kbps, 800);

        // VideoCodecStatusPayload omits cellular telemetry when zero/false & respects 512 B cap
        let desktop_status = serde_json::to_value(VideoCodecStatusPayload::default()).unwrap();
        assert!(desktop_status.get("minBitrateKbps").is_none());
        assert!(desktop_status.get("effectiveFps").is_none());
        assert!(desktop_status.get("lowBandwidthProfile").is_none());

        let cellular_status = VideoCodecStatusPayload {
            active_codec: ActiveVideoCodec::H264,
            hardware_accelerated: true,
            encoder_name: Some("NVIDIA H.264".into()),
            target_bitrate_kbps: 600,
            min_bitrate_kbps: 300,
            effective_fps: 15,
            low_bandwidth_profile: true,
            ..Default::default()
        }
        .sanitized();
        let (_, status_wire) =
            encode_native_payload(&NativeMessage::VideoCodecStatus(cellular_status))
                .expect("encode cellular VideoCodecStatus");
        assert!(status_wire.len() <= MAX_VIDEO_CODEC_STATUS_BYTES);
    }

    #[test]
    fn decode_dirty_tile_to_rgba_handles_lz4_raw_and_edge_clipping() {
        let fb_w = 16u32;
        let fb_h = 16u32;
        let mut src = vec![0u8; (fb_w * fb_h * 4) as usize];
        for (i, px) in src.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            px[0] = (i % 256) as u8;
            px[1] = 128;
            px[2] = 200;
            px[3] = 255;
        }
        let tile = encode_dirty_tile_from_rgba(&src, fb_w, fb_h, 4, 4, 8, 6, 100)
            .expect("encode lossless tile");
        let mut cum = 0usize;
        let (w, h, rgba) = decode_dirty_tile_to_rgba(&tile, fb_w, fb_h, &mut cum)
            .expect("decode tile")
            .expect("non-empty tile");
        assert_eq!((w, h), (8, 6));
        assert_eq!(rgba.len(), 8 * 6 * 4);
        let src_off = (4 * fb_w as usize + 4) * 4;
        assert_eq!(&rgba[0..4], &src[src_off..src_off + 4]);
    }
}
