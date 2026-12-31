use crate::desktop::audio::SessionAudioPacket;
use crate::desktop::native_proto::{
    ActiveVideoCodec, AnnotationEventPayload, AnnotationStatusPayload, AudioCodec,
    ClientAuthPayload, DisplayModeOp, DisplayModeRequestPayload, DisplayModeResponsePayload,
    FileBrowserOp, FileBrowserRequestPayload, FileBrowserResponsePayload, FileChunkPayload,
    FileListRequestPayload, FileListResponsePayload, FileTransferBeginPayload,
    FileTransferCancelPayload, FileTransferEventPayload, FrameDecodeScratch, GamepadEventPayload,
    GamepadStatusKind, GamepadStatusPayload, HeadlessDisplayStatus, HostInstallMode,
    HostTelemetryPayload, HostUpdateRequestPayload, HostUpdateStatusPayload,
    MAX_CHUNKED_FILE_BYTES, MAX_CONCURRENT_FILE_TRANSFERS, MAX_NATIVE_FB_HEIGHT,
    MAX_NATIVE_FB_WIDTH, MAX_NATIVE_MOVES_PER_FRAME, MAX_NATIVE_PACKET_BYTES,
    MAX_NATIVE_TILES_PER_FRAME, MAX_PREAUTH_PACKET_BYTES, MAX_SHELL_IO_BYTES,
    MAX_SUBSCRIBED_MONITORS, MoveRect, NATIVE_DEFAULT_PORT, NATIVE_PROTOCOL_VERSION,
    NativeClipboardImage, NativeFrameUpdate, NativeMessage, NativePenEvent,
    NativePinchGestureEvent, PenPhase, PinchPhase, PowerActionKind, PowerActionRequestPayload,
    PowerActionResultPayload, PrivacyCurtainRequestPayload, PrivacyCurtainStatusPayload,
    RELATIVE_MOUSE_BUTTON_MASK, RELATIVE_MOUSE_DELTA_MAX, RemoteCursorShape, RemoteShellKind,
    ShellControlPayload, ShellEventPayload, ShellIoPayload, SubscribeMonitorsPayload,
    SupportChatEventPayload, SupportChatMessagePayload, TokenRole, TouchEventPayload, TouchPhase,
    VideoCodecConfigPayload, VideoCodecMode, VideoCodecStatusPayload, WindowControlRequestPayload,
    WindowControlResponsePayload, apply_frame_update_to_rgba_with_scratch,
    build_client_tls_config, cert_sha256_bytes, coalesce_pinch_scale_ppm,
    coalesce_relative_mouse_deltas, compute_client_auth_hmac, decode_cursor_shape_update,
    decode_dirty_tile_to_rgba, read_native_message_or_eof_with_size,
    read_native_message_with_limit, verify_server_auth_hmac, write_clipboard_image_set,
    write_native_message,
};
use crate::desktop::power::parse_and_normalize_mac;
use crate::desktop::quic_transport::{
    Connection as QuicConnection, ConnectionError as QuicConnectionError, Endpoint as QuicEndpoint,
    QUIC_ERR_DISALLOWED_MESSAGE, QUIC_ERR_GRACEFUL_CLOSE, QUIC_ERR_INVALID_LANE,
    QUIC_ERR_PROTOCOL_ERROR, QuicLaneId, RecvStream as QuicRecvStream,
    SendStream as QuicSendStream, VarInt as QuicVarInt, client_outbound_lane_for_message,
    connect_quic_peer, decode_audio_datagram, extract_quic_peer_cert_sha256,
    is_allowed_on_host_to_client_lane, read_lane_header, read_quic_connection_telemetry,
    rebind_quic_client_endpoint, write_lane_header,
};
use crate::desktop::session_recorder::RecordingTapSlot;
use crate::desktop::ssh_tunnel::{TransportStream, connect_host_transport};
use crate::desktop::ui_tree::{UiTreeRequestPayload, UiTreeResponsePayload};
use crate::desktop::video_codec::{
    DecodedVideoFrameMeta, MfVideoDecoder, probe_client_video_capabilities,
    sample_mean_luma_rgba,
};
use crate::types::{
    ActiveTransportKind, HostConfig, MonitorInfo, NativeTransportMode, RgbaFrame, SessionTelemetry,
};
use rand::RngCore;
use rustls::pki_types::ServerName;
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncWriteExt, BufReader};
use tokio::sync::{broadcast, mpsc, oneshot, watch};
use tokio_rustls::TlsConnector;

const NATIVE_EVENT_CHANNEL_CAPACITY: usize = 4;
const MAX_HOST_VERSION_CHARS: usize = 32;
const MAX_AUDIO_STATUS_MESSAGE_CHARS: usize = 160;

/// Sanitize host-supplied audio status text so untrusted remote hosts cannot inject control chars.
fn normalize_audio_status_message(raw: Option<String>) -> Option<String> {
    let raw = raw?;
    let cleaned: String = raw
        .trim()
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'))
        .take(MAX_AUDIO_STATUS_MESSAGE_CHARS)
        .collect();
    if cleaned.is_empty() {
        None
    } else {
        Some(cleaned)
    }
}

/// Lock-minimal, swappable low-latency sink for incoming audio packets (`NativeAudioFrame` Opus or
/// `DirectRdp` decoded 48 kHz stereo PCM).
/// Detached/headless sessions leave the slot empty so audio frames drop in O(1) without blocking video.
/// Optionally gated by `(active_conn_id, expected_conn_id)` so a closing connection during `reconnect()`
/// can never interleave stale audio packets with the replacement connection.
type AudioSinkEntry = (mpsc::Sender<SessionAudioPacket>, Option<Arc<AtomicU32>>);

#[derive(Clone, Default)]
pub struct AudioSinkSlot {
    inner: Arc<Mutex<Option<AudioSinkEntry>>>,
    conn_gate: Option<(Arc<AtomicU64>, u64)>,
}

impl AudioSinkSlot {
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns a connection-scoped view sharing the same sink slot that drops frames once
    /// `active_conn_id` advances past `expected_conn_id`.
    pub fn scoped(&self, active_conn_id: Arc<AtomicU64>, expected_conn_id: u64) -> Self {
        Self {
            inner: self.inner.clone(),
            conn_gate: Some((active_conn_id, expected_conn_id)),
        }
    }

    pub fn attach(&self, tx: mpsc::Sender<SessionAudioPacket>) {
        self.attach_with_depth(tx, None);
    }

    pub fn attach_with_depth(
        &self,
        tx: mpsc::Sender<SessionAudioPacket>,
        queued_ms: Option<Arc<AtomicU32>>,
    ) {
        if let Ok(mut guard) = self.inner.lock() {
            *guard = Some((tx, queued_ms));
        }
    }

    pub fn detach(&self) {
        if let Ok(mut guard) = self.inner.lock() {
            *guard = None;
        }
    }

    /// Returns the attached audio player's current queued jitter-buffer depth in milliseconds
    /// (or `0` if detached / unavailable / superseded by a newer connection), used by RDPSND
    /// `playback_latency()` pacing.
    pub fn queued_latency_ms(&self) -> u32 {
        if let Some((ref active, expected)) = self.conn_gate
            && active.load(Ordering::Acquire) != expected
        {
            return 0;
        }
        if let Ok(guard) = self.inner.lock()
            && let Some((_, Some(ref depth))) = *guard
        {
            return depth.load(Ordering::Relaxed);
        }
        0
    }

    pub fn try_push(&self, frame: impl Into<SessionAudioPacket>) {
        if let Some((ref active, expected)) = self.conn_gate
            && active.load(Ordering::Acquire) != expected
        {
            return;
        }
        if let Ok(guard) = self.inner.lock()
            && let Some((ref tx, _)) = *guard
        {
            let _ = tx.try_send(frame.into());
        }
    }
}

/// Lock-minimal, connection-scoped sink delivering decoded `RemoteCursorShape` updates directly
/// into `DesktopSession::cursor_tx` via `send_replace` (bypassing the 4-slot video event queue).
#[derive(Clone)]
pub struct CursorSinkSlot {
    tx: watch::Sender<Option<Arc<RemoteCursorShape>>>,
    conn_gate: Option<(Arc<AtomicU64>, u64)>,
}

impl CursorSinkSlot {
    pub fn new(tx: watch::Sender<Option<Arc<RemoteCursorShape>>>) -> Self {
        Self {
            tx,
            conn_gate: None,
        }
    }

    pub fn scoped(&self, active_conn_id: Arc<AtomicU64>, expected_conn_id: u64) -> Self {
        Self {
            tx: self.tx.clone(),
            conn_gate: Some((active_conn_id, expected_conn_id)),
        }
    }

    pub fn publish(&self, shape: Option<Arc<RemoteCursorShape>>) {
        let gate = self.conn_gate.as_ref();
        // Serialize the connection-ID check under `watch::Sender`'s internal lock so a closing
        // reader task can never overwrite a fresh reconnect/dispose `send_replace(None)`!
        self.tx.send_if_modified(|slot| {
            if let Some((active, expected)) = gate
                && active.load(Ordering::Acquire) != *expected
            {
                return false;
            }
            *slot = shape;
            true
        });
    }
}

/// Event delivered on a dedicated per-session remote ConPTY shell broadcast channel (strictly FIFO
/// for `Opened -> Output* -> Exited`, bypassing the 4-slot video event queue and `/ws/events` JSON).
#[derive(Debug, Clone)]
pub enum RemoteShellUpdate {
    Opened {
        shell_id: u32,
        shell_kind: RemoteShellKind,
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

/// Lock-free, connection-scoped sink delivering remote ConPTY shell events/output directly into
/// `DesktopSession::shell_events_tx` so high-throughput terminal output never stalls video frames.
#[derive(Clone)]
pub struct ShellSinkSlot {
    tx: broadcast::Sender<RemoteShellUpdate>,
    conn_gate: Option<(Arc<AtomicU64>, u64)>,
}

impl ShellSinkSlot {
    pub fn new(tx: broadcast::Sender<RemoteShellUpdate>) -> Self {
        Self {
            tx,
            conn_gate: None,
        }
    }

    pub fn scoped(&self, active_conn_id: Arc<AtomicU64>, expected_conn_id: u64) -> Self {
        Self {
            tx: self.tx.clone(),
            conn_gate: Some((active_conn_id, expected_conn_id)),
        }
    }

    pub fn publish(&self, update: RemoteShellUpdate) {
        if let Some((ref active, expected)) = self.conn_gate
            && active.load(Ordering::Acquire) != expected
        {
            return;
        }
        let _ = self.tx.send(update);
    }
}

/// Raw Annex-B H.264 / HEVC access unit delivered straight to an external hardware decoder
/// (e.g. iOS VideoToolbox / Android MediaCodec) bypassing Windows Media Foundation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawVideoFrame {
    pub monitor_index: u32,
    pub codec: ActiveVideoCodec,
    pub width: u32,
    pub height: u32,
    pub seq: u64,
    pub is_keyframe: bool,
    pub bitrate_kbps: u32,
    pub annex_b: Vec<u8>,
}

/// Lock-minimal, connection-scoped sink delivering raw Annex-B `0x44 VideoFrame` access units
/// to an external hardware decoder without dropping P-frames silently on full channels.
#[derive(Clone, Default)]
pub struct RawVideoSinkSlot {
    inner: Arc<Mutex<Option<mpsc::Sender<RawVideoFrame>>>>,
    conn_gate: Option<(Arc<AtomicU64>, u64)>,
}

impl RawVideoSinkSlot {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_sender(tx: mpsc::Sender<RawVideoFrame>) -> Self {
        Self {
            inner: Arc::new(Mutex::new(Some(tx))),
            conn_gate: None,
        }
    }

    pub fn scoped(&self, active_conn_id: Arc<AtomicU64>, expected_conn_id: u64) -> Self {
        Self {
            inner: self.inner.clone(),
            conn_gate: Some((active_conn_id, expected_conn_id)),
        }
    }

    pub fn attach(&self, tx: mpsc::Sender<RawVideoFrame>) {
        if let Ok(mut guard) = self.inner.lock() {
            *guard = Some(tx);
        }
    }

    pub fn detach(&self) {
        if let Ok(mut guard) = self.inner.lock() {
            *guard = None;
        }
    }

    /// Awaits bounded channel capacity to deliver `frame` (preserving H.264/HEVC P-frame DPB
    /// continuity). Returns `false` if detached, superseded by a newer connection, or closed.
    pub async fn send(&self, frame: RawVideoFrame) -> bool {
        if let Some((ref active, expected)) = self.conn_gate
            && active.load(Ordering::Acquire) != expected
        {
            return false;
        }
        let tx = self.inner.lock().ok().and_then(|guard| guard.clone());
        match tx {
            Some(tx) => tx.send(frame).await.is_ok(),
            None => false,
        }
    }
}

/// Single decoded RGBA8888 dirty rectangle extracted from a `0x10 FrameUpdate` while external
/// hardware video decoding is active (lossless RGB444 text refinement patch).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedTilePatch {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Decoded dirty-rectangle overlay batch emitted to an external GPU compositor (Metal / Vulkan)
/// while hardware H.264 / HEVC video decoding is active.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedTileOverlay {
    pub monitor_index: u32,
    pub frame_width: u32,
    pub frame_height: u32,
    pub seq: u64,
    pub is_full_frame: bool,
    pub moves: Vec<MoveRect>,
    pub tiles: Vec<DecodedTilePatch>,
}

/// Lock-minimal, connection-scoped sink delivering decoded lossless tile overlays to an external
/// GPU compositor during hardware video streaming.
#[derive(Clone, Default)]
pub struct TileOverlaySinkSlot {
    inner: Arc<Mutex<Option<mpsc::Sender<DecodedTileOverlay>>>>,
    conn_gate: Option<(Arc<AtomicU64>, u64)>,
}

impl TileOverlaySinkSlot {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_sender(tx: mpsc::Sender<DecodedTileOverlay>) -> Self {
        Self {
            inner: Arc::new(Mutex::new(Some(tx))),
            conn_gate: None,
        }
    }

    pub fn scoped(&self, active_conn_id: Arc<AtomicU64>, expected_conn_id: u64) -> Self {
        Self {
            inner: self.inner.clone(),
            conn_gate: Some((active_conn_id, expected_conn_id)),
        }
    }

    pub fn attach(&self, tx: mpsc::Sender<DecodedTileOverlay>) {
        if let Ok(mut guard) = self.inner.lock() {
            *guard = Some(tx);
        }
    }

    pub fn detach(&self) {
        if let Ok(mut guard) = self.inner.lock() {
            *guard = None;
        }
    }

    pub fn try_push(&self, overlay: DecodedTileOverlay) -> bool {
        if let Some((ref active, expected)) = self.conn_gate
            && active.load(Ordering::Acquire) != expected
        {
            return false;
        }
        if let Ok(guard) = self.inner.lock()
            && let Some(ref tx) = *guard
        {
            return tx.try_send(overlay).is_ok();
        }
        false
    }

    pub async fn send(&self, overlay: DecodedTileOverlay) -> bool {
        if let Some((ref active, expected)) = self.conn_gate
            && active.load(Ordering::Acquire) != expected
        {
            return false;
        }
        let tx = self.inner.lock().ok().and_then(|guard| guard.clone());
        match tx {
            Some(tx) => tx.send(overlay).await.is_ok(),
            None => false,
        }
    }
}

/// Lock-minimal, connection-scoped sink for high-frequency `0x4C GamepadStatus` updates
/// (including up to 30 Hz rumble haptic feedback) bypassing the 4-slot video UI event queue.
#[derive(Clone, Default)]
pub struct GamepadStatusSinkSlot {
    inner: Arc<Mutex<Option<mpsc::Sender<GamepadStatusPayload>>>>,
    conn_gate: Option<(Arc<AtomicU64>, u64)>,
}

impl GamepadStatusSinkSlot {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_sender(tx: mpsc::Sender<GamepadStatusPayload>) -> Self {
        Self {
            inner: Arc::new(Mutex::new(Some(tx))),
            conn_gate: None,
        }
    }

    pub fn scoped(&self, active_conn_id: Arc<AtomicU64>, expected_conn_id: u64) -> Self {
        Self {
            inner: self.inner.clone(),
            conn_gate: Some((active_conn_id, expected_conn_id)),
        }
    }

    pub fn attach(&self, tx: mpsc::Sender<GamepadStatusPayload>) {
        if let Ok(mut guard) = self.inner.lock() {
            *guard = Some(tx);
        }
    }

    pub fn detach(&self) {
        if let Ok(mut guard) = self.inner.lock() {
            *guard = None;
        }
    }

    pub fn try_push(&self, status: GamepadStatusPayload) -> bool {
        if let Some((ref active, expected)) = self.conn_gate
            && active.load(Ordering::Acquire) != expected
        {
            return false;
        }
        if let Ok(guard) = self.inner.lock()
            && let Some(ref tx) = *guard
        {
            return tx.try_send(status).is_ok();
        }
        false
    }
}

/// Wire-ordered external media item emitted directly from `reader_task` to an external mobile
/// hardware decoder / GPU compositor (`ExternalMediaSinkSlot`) without cross-channel reordering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExternalMediaFrame {
    Video(RawVideoFrame),
    TileOverlay(DecodedTileOverlay),
}

/// Non-blocking, connection-scoped callback sink preserving exact wire order between
/// `0x44 VideoFrame` access units and `0x10 FrameUpdate` lossless tile overlays so a slow or
/// backgrounded mobile hardware decoder can never stall `reader_task`.
#[derive(Clone)]
pub struct ExternalMediaSinkSlot {
    handler: Arc<dyn Fn(ExternalMediaFrame) + Send + Sync>,
    conn_gate: Option<(Arc<AtomicU64>, u64)>,
}

impl ExternalMediaSinkSlot {
    pub fn new(handler: Arc<dyn Fn(ExternalMediaFrame) + Send + Sync>) -> Self {
        Self {
            handler,
            conn_gate: None,
        }
    }

    pub fn scoped(&self, active_conn_id: Arc<AtomicU64>, expected_conn_id: u64) -> Self {
        Self {
            handler: self.handler.clone(),
            conn_gate: Some((active_conn_id, expected_conn_id)),
        }
    }

    pub fn push(&self, item: ExternalMediaFrame) -> bool {
        if let Some((ref active, expected)) = self.conn_gate
            && active.load(Ordering::Acquire) != expected
        {
            return false;
        }
        (self.handler)(item);
        true
    }
}

/// Configures external hardware H.264 / HEVC video decoding (e.g. iOS VideoToolbox / Android
/// MediaCodec) for [`connect_direct_native_with_options`], bypassing `MfVideoDecoder`.
#[derive(Clone)]
pub struct ExternalVideoConfig {
    pub h264_capable: bool,
    pub hevc_capable: bool,
    pub multi_monitor_video_capable: bool,
    pub raw_video_sink: RawVideoSinkSlot,
    pub tile_overlay_sink: Option<TileOverlaySinkSlot>,
    /// Optional unified non-blocking wire-ordered sink receiving both `VideoFrame` and
    /// `DecodedTileOverlay` in strict wire order (takes precedence over `raw_video_sink` /
    /// `tile_overlay_sink` when set).
    pub ordered_media_sink: Option<ExternalMediaSinkSlot>,
}

/// Extended client connection options for [`connect_direct_native_with_options`].
/// `Default::default()` preserves 100% unchanged Windows desktop behavior.
#[derive(Clone, Default)]
pub struct NativeClientOptions {
    /// Optional override for `ClientAuthPayload::client_name` (defaults to `"VersyxDesk"`).
    pub client_name: Option<String>,
    /// Optional external hardware video decoder & lossless tile overlay hooks (mobile FFI).
    pub external_video: Option<ExternalVideoConfig>,
    /// Optional dedicated high-rate sink for `0x4C GamepadStatus` (policy / slot / 30 Hz rumble).
    pub gamepad_status_sink: Option<GamepadStatusSinkSlot>,
    /// Advertise `0x3F TouchEvent` native multi-touch support in `ClientAuthPayload`.
    pub touch_input_capable: bool,
    /// Advertise `0x3E GamepadEvent` / `0x4C GamepadStatus` virtual controller support.
    pub gamepad_capable: bool,
    /// Advertise cellular-friendly ABR bounds (`0x34` / `0x45`) in `ClientAuthPayload`.
    pub mobile_abr_capable: bool,
    /// Optional initial `0x34 VideoCodecConfig` sent automatically post-auth when video is supported.
    pub initial_video_config: Option<VideoCodecConfigPayload>,
}

/// Decodes a `0x10 NativeFrameUpdate` into standalone RGBA8888 dirty-rect patches suitable for
/// direct GPU texture compositing over an external hardware video surface.
pub fn decode_frame_update_to_tile_overlay(
    update: &NativeFrameUpdate,
) -> Result<DecodedTileOverlay, String> {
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
    let mut moves = Vec::with_capacity(update.moves.len());
    for m in &update.moves {
        if m.w == 0 || m.h == 0 || m.src_x < 0 || m.src_y < 0 || m.dst_x < 0 || m.dst_y < 0 {
            continue;
        }
        let sx = m.src_x as u32;
        let sy = m.src_y as u32;
        let dx = m.dst_x as u32;
        let dy = m.dst_y as u32;
        if sx >= update.width
            || sy >= update.height
            || dx >= update.width
            || dy >= update.height
        {
            continue;
        }
        let cw = m.w.min(update.width - sx).min(update.width - dx);
        let ch = m.h.min(update.height - sy).min(update.height - dy);
        if cw == 0 || ch == 0 || (sx == dx && sy == dy) {
            continue;
        }
        moves.push(MoveRect {
            src_x: m.src_x,
            src_y: m.src_y,
            dst_x: m.dst_x,
            dst_y: m.dst_y,
            w: cw,
            h: ch,
        });
    }
    let mut cumulative_decoded = 0usize;
    let mut tiles = Vec::with_capacity(update.tiles.len());
    for tile in &update.tiles {
        if let Some((width, height, rgba)) =
            decode_dirty_tile_to_rgba(tile, update.width, update.height, &mut cumulative_decoded)?
        {
            tiles.push(DecodedTilePatch {
                x: tile.x,
                y: tile.y,
                width,
                height,
                rgba,
            });
        }
    }
    Ok(DecodedTileOverlay {
        monitor_index: update.monitor_index,
        frame_width: update.width,
        frame_height: update.height,
        seq: update.seq,
        is_full_frame: is_full_screen_polish_update(update),
        moves,
        tiles,
    })
}

fn sanitize_client_name_override(raw: Option<&str>) -> String {
    let cleaned = raw
        .map(|s| {
            s.chars()
                .filter(|c| {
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
                .collect::<String>()
                .trim()
                .chars()
                .take(64)
                .collect::<String>()
        })
        .unwrap_or_default();
    if cleaned.is_empty() {
        "VersyxDesk".to_string()
    } else {
        cleaned
    }
}

fn normalize_host_version(raw: &str) -> Option<String> {
    let cleaned: String = raw
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+' | '_'))
        .take(MAX_HOST_VERSION_CHARS)
        .collect();
    if cleaned.is_empty() {
        None
    } else {
        Some(cleaned)
    }
}

fn normalize_host_install_mode(raw: Option<&str>) -> Option<HostInstallMode> {
    match raw.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
        Some("service") => Some(HostInstallMode::Service),
        Some("standalone") => Some(HostInstallMode::Standalone),
        _ => None,
    }
}

#[derive(Debug, Clone)]
pub enum DirectNativeEvent {
    ApprovalPending {
        timeout_secs: u32,
    },
    Ready {
        width: u32,
        height: u32,
        name: String,
        host_version: Option<String>,
        monitors: Vec<MonitorInfo>,
        active_monitor: u32,
        audio_supported: bool,
        audio_allowed: bool,
        clipboard_image_supported: bool,
        telemetry_supported: bool,
        ui_automation_supported: bool,
        ui_automation_allowed: bool,
        remote_update_supported: bool,
        remote_update_allowed: bool,
        host_install_mode: Option<HostInstallMode>,
        cursor_shape_supported: bool,
        multi_monitor_supported: bool,
        file_transfer_v2_supported: bool,
        max_chunked_file_bytes: u64,
        power_actions_supported: bool,
        power_actions_allowed: bool,
        host_mac_address: Option<String>,
        display_resize_supported: bool,
        display_resize_allowed: bool,
        headless_display: Option<HeadlessDisplayStatus>,
        privacy_curtain_supported: bool,
        privacy_curtain_allowed: bool,
        privacy_curtain_active: bool,
        privacy_curtain_local_input_locked: bool,
        video_h264_supported: bool,
        video_hevc_supported: bool,
        video_encoder_name: Option<String>,
        token_label: Option<String>,
        token_role: Option<TokenRole>,
        token_expires_at: Option<String>,
        input_allowed: bool,
        clipboard_allowed: bool,
        files_allowed: bool,
        window_control_supported: bool,
        relative_mouse_supported: bool,
        pen_input_supported: bool,
        precision_gesture_supported: bool,
        annotations_supported: bool,
        annotations_allowed: bool,
        support_chat_supported: bool,
        support_chat_allowed: bool,
        remote_shell_supported: bool,
        remote_shell_allowed: bool,
        file_browser_supported: bool,
        file_browser_allowed: bool,
        touch_input_supported: bool,
        gamepad_supported: bool,
        gamepad_allowed: bool,
        gamepad_driver_available: bool,
        mobile_abr_supported: bool,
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
    Clipboard(String),
    ClipboardImage(NativeClipboardImage),
    Telemetry(SessionTelemetry),
    HostUpdateStatus(HostUpdateStatusPayload),
    FileTransferAck {
        filename: String,
        ok: bool,
        saved_path: Option<String>,
        error: Option<String>,
    },
    AudioStatus {
        allowed: bool,
        active: bool,
        message: Option<String>,
    },
    DisplayModeUpdate {
        seq: u64,
        response: DisplayModeResponsePayload,
    },
    PrivacyCurtainStatus(PrivacyCurtainStatusPayload),
    AnnotationStatus(AnnotationStatusPayload),
    SupportChatEvent(SupportChatEventPayload),
    RemoteShellPolicy {
        allowed: bool,
        message: Option<String>,
    },
    FileBrowserPolicy(bool),
    PowerActionsPolicy(bool),
    GamepadStatus(GamepadStatusPayload),
    VideoCodecStatus(VideoCodecStatusPayload),
    DecoderDiag(String),
    Error(String),
    Closed,
}

#[derive(Debug)]
enum NativeOutbound {
    Mouse {
        x: i32,
        y: i32,
        button_mask: u8,
        wheel_delta_y: i16,
        wheel_delta_x: i16,
    },
    Key {
        keysym: u32,
        pressed: bool,
    },
    Clipboard(String),
    ClipboardImage(Arc<NativeClipboardImage>),
    SelectMonitor(u32),
    SubscribeMonitors(Vec<u32>),
    MonitorMouse {
        monitor_index: u32,
        x: i32,
        y: i32,
        button_mask: u8,
        wheel_delta_y: i16,
        wheel_delta_x: i16,
    },
    RelativeMouse {
        dx: i32,
        dy: i32,
        button_mask: u8,
        wheel_delta_y: i16,
        wheel_delta_x: i16,
    },
    PenEvent(NativePenEvent),
    PinchGesture(NativePinchGestureEvent),
    AnnotationEvent(AnnotationEventPayload),
    SupportChatMessage(SupportChatMessagePayload),
    RequestKeyframe,
    FileUpload {
        filename: String,
        data: Vec<u8>,
    },
    SetAudio(bool),
    UiTreeRequest(UiTreeRequestPayload),
    HostUpdateRequest(HostUpdateRequestPayload),
    FileListRequest(FileListRequestPayload),
    FileTransferBegin(FileTransferBeginPayload),
    FileTransferCancel(FileTransferCancelPayload),
    PowerActionRequest(PowerActionRequestPayload),
    DisplayModeRequest(DisplayModeRequestPayload),
    PrivacyCurtainRequest(PrivacyCurtainRequestPayload),
    VideoCodecConfig(VideoCodecConfigPayload),
    WindowControlRequest(WindowControlRequestPayload),
    ShellControl(ShellControlPayload),
    FileBrowserRequest(FileBrowserRequestPayload),
    TouchEvent(TouchEventPayload),
    GamepadEvent(GamepadEventPayload),
    Close,
}

const MAX_PENDING_UI_TREE_REQUESTS: usize = 4;
const MAX_PENDING_WINDOW_CONTROL_REQUESTS: usize = 4;
const MAX_PENDING_FILE_LIST_REQUESTS: usize = 4;
const MAX_PENDING_FILE_BROWSER_REQUESTS: usize = 4;
const MAX_PENDING_POWER_REQUESTS: usize = 2;
const MAX_PENDING_DISPLAY_REQUESTS: usize = 4;
const CLIENT_SHELL_IN_QUEUE_CAPACITY: usize = 32;
const CLIENT_BULK_CHUNK_QUEUE_CAPACITY: usize = 2;
const CLIENT_TRANSFER_SINK_CAPACITY: usize = 8;

/// Wire message routed directly to an active chunked transfer task (bypasses video `ev_tx`).
#[derive(Debug, Clone)]
pub enum FileTransferWireMessage {
    Chunk(FileChunkPayload),
    Event(FileTransferEventPayload),
}

type PendingUiReqMap = Arc<Mutex<HashMap<u64, oneshot::Sender<UiTreeResponsePayload>>>>;
type PendingWindowControlReqMap =
    Arc<Mutex<HashMap<u64, oneshot::Sender<WindowControlResponsePayload>>>>;
type PendingFileListReqMap = Arc<Mutex<HashMap<u64, oneshot::Sender<FileListResponsePayload>>>>;
type PendingFileBrowserReqMap =
    Arc<Mutex<HashMap<u64, oneshot::Sender<FileBrowserResponsePayload>>>>;
type PendingPowerReqMap = Arc<Mutex<HashMap<u64, oneshot::Sender<PowerActionResultPayload>>>>;
type PendingDisplayReqMap =
    Arc<Mutex<HashMap<u64, oneshot::Sender<(u64, DisplayModeResponsePayload)>>>>;
type TransferSinkMap = Arc<Mutex<HashMap<u64, mpsc::Sender<FileTransferWireMessage>>>>;

struct PendingUiReqGuard {
    map: PendingUiReqMap,
    request_id: u64,
}

impl Drop for PendingUiReqGuard {
    fn drop(&mut self) {
        self.map
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.request_id);
    }
}

struct PendingWindowControlReqGuard {
    map: PendingWindowControlReqMap,
    request_id: u64,
}

impl Drop for PendingWindowControlReqGuard {
    fn drop(&mut self) {
        self.map
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.request_id);
    }
}

struct PendingFileListReqGuard {
    map: PendingFileListReqMap,
    request_id: u64,
}

impl Drop for PendingFileListReqGuard {
    fn drop(&mut self) {
        self.map
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.request_id);
    }
}

struct PendingFileBrowserReqGuard {
    map: PendingFileBrowserReqMap,
    request_id: u64,
}

impl Drop for PendingFileBrowserReqGuard {
    fn drop(&mut self) {
        self.map
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.request_id);
    }
}

struct PendingPowerReqGuard {
    map: PendingPowerReqMap,
    request_id: u64,
}

impl Drop for PendingPowerReqGuard {
    fn drop(&mut self) {
        self.map
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.request_id);
    }
}

struct PendingDisplayReqGuard {
    map: PendingDisplayReqMap,
    request_id: u64,
}

impl Drop for PendingDisplayReqGuard {
    fn drop(&mut self) {
        self.map
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.request_id);
    }
}

/// RAII guard unregistering a chunked transfer wire sink when the transfer task finishes or cancels.
pub struct TransferSinkGuard {
    map: TransferSinkMap,
    transfer_id: u64,
}

impl Drop for TransferSinkGuard {
    fn drop(&mut self) {
        self.map
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.transfer_id);
    }
}

#[derive(Clone)]
pub struct DirectNativeHandle {
    tx: mpsc::UnboundedSender<NativeOutbound>,
    /// Dedicated high-priority input channel decoupled from Control/Bulk backpressure so mouse,
    /// keyboard, touch, pen, pinch, and gamepad events never stall behind file transfers or RPCs.
    input_tx: mpsc::UnboundedSender<NativeOutbound>,
    shell_in_tx: mpsc::Sender<ShellIoPayload>,
    bulk_tx: mpsc::Sender<FileChunkPayload>,
    shutdown_tx: watch::Sender<bool>,
    network_changed_tx: watch::Sender<u64>,
    closed_rx: watch::Receiver<bool>,
    closed_sync: Arc<(Mutex<bool>, Condvar)>,
    ui_automation_supported: Arc<AtomicBool>,
    remote_update_supported: Arc<AtomicBool>,
    file_transfer_v2_supported: Arc<AtomicBool>,
    max_chunked_file_bytes: Arc<AtomicU64>,
    power_actions_supported: Arc<AtomicBool>,
    display_resize_supported: Arc<AtomicBool>,
    privacy_curtain_supported: Arc<AtomicBool>,
    video_codec_supported: Arc<AtomicBool>,
    window_control_supported: Arc<AtomicBool>,
    relative_mouse_supported: Arc<AtomicBool>,
    pen_input_supported: Arc<AtomicBool>,
    precision_gesture_supported: Arc<AtomicBool>,
    annotations_supported: Arc<AtomicBool>,
    support_chat_supported: Arc<AtomicBool>,
    remote_shell_supported: Arc<AtomicBool>,
    file_browser_supported: Arc<AtomicBool>,
    touch_input_supported: Arc<AtomicBool>,
    gamepad_supported: Arc<AtomicBool>,
    mobile_abr_supported: Arc<AtomicBool>,
    next_ui_req_id: Arc<AtomicU64>,
    pending_ui_reqs: PendingUiReqMap,
    next_window_control_req_id: Arc<AtomicU64>,
    pending_window_control_reqs: PendingWindowControlReqMap,
    next_file_list_req_id: Arc<AtomicU64>,
    pending_file_list_reqs: PendingFileListReqMap,
    next_file_browser_req_id: Arc<AtomicU64>,
    pending_file_browser_reqs: PendingFileBrowserReqMap,
    next_power_req_id: Arc<AtomicU64>,
    pending_power_reqs: PendingPowerReqMap,
    next_display_req_id: Arc<AtomicU64>,
    pending_display_reqs: PendingDisplayReqMap,
    active_transfer_sinks: TransferSinkMap,
}

impl DirectNativeHandle {
    pub fn send_mouse(&self, x: i32, y: i32, mask: u32) {
        let _ = self.input_tx.send(NativeOutbound::Mouse {
            x,
            y,
            button_mask: (mask & 0x07) as u8,
            wheel_delta_y: 0,
            wheel_delta_x: 0,
        });
    }

    pub fn send_wheel(&self, x: i32, y: i32, mask: u32, delta_y: i16, delta_x: i16) {
        let _ = self.input_tx.send(NativeOutbound::Mouse {
            x,
            y,
            button_mask: (mask & 0x07) as u8,
            wheel_delta_y: delta_y,
            wheel_delta_x: delta_x,
        });
    }

    pub fn send_key(&self, keysym: u32, pressed: bool) {
        let _ = self.input_tx.send(NativeOutbound::Key { keysym, pressed });
    }

    pub fn send_clipboard(&self, text: &str) {
        let _ = self.tx.send(NativeOutbound::Clipboard(text.to_string()));
    }

    pub fn send_clipboard_image(&self, image: Arc<NativeClipboardImage>) {
        let _ = self.tx.send(NativeOutbound::ClipboardImage(image));
    }

    pub fn select_monitor(&self, monitor_index: u32) {
        let _ = self.tx.send(NativeOutbound::SelectMonitor(monitor_index));
    }

    pub fn subscribe_monitors(&self, monitors: Vec<u32>) {
        let clean = SubscribeMonitorsPayload::new(monitors).monitors;
        let _ = self.tx.send(NativeOutbound::SubscribeMonitors(clean));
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
        let _ = self.input_tx.send(NativeOutbound::MonitorMouse {
            monitor_index,
            x,
            y,
            button_mask: (mask & 0x07) as u8,
            wheel_delta_y: delta_y,
            wheel_delta_x: delta_x,
        });
    }

    /// Sends a raw relative mouse delta (`0x36 RelativeMouseEvent`) when supported by the host.
    /// Never transmits `0x36` to legacy `<= v0.1.25` hosts (`!relative_mouse_supported`).
    pub fn send_relative_mouse(
        &self,
        dx: i32,
        dy: i32,
        button_mask: u8,
        delta_y: i16,
        delta_x: i16,
    ) -> bool {
        if !self.relative_mouse_supported.load(Ordering::Acquire) {
            return false;
        }
        self.input_tx
            .send(NativeOutbound::RelativeMouse {
                dx: dx.clamp(-RELATIVE_MOUSE_DELTA_MAX, RELATIVE_MOUSE_DELTA_MAX),
                dy: dy.clamp(-RELATIVE_MOUSE_DELTA_MAX, RELATIVE_MOUSE_DELTA_MAX),
                button_mask: button_mask & RELATIVE_MOUSE_BUTTON_MASK,
                wheel_delta_y: delta_y,
                wheel_delta_x: delta_x,
            })
            .is_ok()
    }

    /// Sends a Windows Ink stylus event (`0x37 PenEvent`) when supported by the host.
    /// Never transmits `0x37` to legacy `<= v0.1.25` hosts (`!pen_input_supported`).
    pub fn send_pen_event(&self, event: NativePenEvent) -> bool {
        if !self.pen_input_supported.load(Ordering::Acquire) {
            return false;
        }
        self.input_tx
            .send(NativeOutbound::PenEvent(event.sanitized()))
            .is_ok()
    }

    /// Sends a Direct Manipulation pinch gesture (`0x38 PinchGestureEvent`) when supported.
    /// Never transmits `0x38` to legacy `<= v0.1.25` hosts (`!precision_gesture_supported`).
    pub fn send_pinch_gesture(&self, event: NativePinchGestureEvent) -> bool {
        if !self.precision_gesture_supported.load(Ordering::Acquire) {
            return false;
        }
        self.input_tx
            .send(NativeOutbound::PinchGesture(event.sanitized()))
            .is_ok()
    }

    pub fn touch_input_supported(&self) -> bool {
        self.touch_input_supported.load(Ordering::Acquire)
    }

    pub fn gamepad_supported(&self) -> bool {
        self.gamepad_supported.load(Ordering::Acquire)
    }

    pub fn mobile_abr_supported(&self) -> bool {
        self.mobile_abr_supported.load(Ordering::Acquire)
    }

    /// Sends a native multi-touch frame (`0x3F TouchEvent`, strictly human-only).
    /// Never transmits `0x3F` to legacy `<= v0.2.0` hosts (`!touch_input_supported`).
    pub fn send_touch_event(&self, event: TouchEventPayload) -> Result<(), String> {
        if !self.touch_input_supported.load(Ordering::Acquire) {
            return Err(
                "Remote host does not support native multi-touch input (upgrade VersyxDesk Host to v0.2.1+)."
                    .into(),
            );
        }
        let clean = event.validated()?;
        self.input_tx
            .send(NativeOutbound::TouchEvent(clean))
            .map_err(|_| "Versyx Native connection is closed.".to_string())
    }

    /// Sends a virtual Xbox 360 gamepad report (`0x3E GamepadEvent`, opt-in Owner-only).
    /// Never transmits `0x3E` to legacy `<= v0.2.0` or non-Owner connections (`!gamepad_supported`).
    pub fn send_gamepad_event(&self, event: GamepadEventPayload) -> Result<(), String> {
        if !self.gamepad_supported.load(Ordering::Acquire) {
            return Err(
                "Remote host does not support virtual gamepad forwarding (requires Owner token and VersyxDesk Host v0.2.1+)."
                    .into(),
            );
        }
        let clean = event.validated()?;
        self.input_tx
            .send(NativeOutbound::GamepadEvent(clean))
            .map_err(|_| "Versyx Native connection is closed.".to_string())
    }

    /// Sends an attended support laser pointer or freehand annotation event (`0x39 AnnotationEvent`).
    /// Never transmits `0x39` to legacy `<= v0.1.26` hosts (`!annotations_supported`).
    pub fn send_annotation_event(&self, event: AnnotationEventPayload) -> bool {
        if !self.annotations_supported.load(Ordering::Acquire) {
            return false;
        }
        self.input_tx
            .send(NativeOutbound::AnnotationEvent(event.sanitized()))
            .is_ok()
    }

    /// Sends an attended support chat message (`0x3A SupportChatMessage`) to the remote host.
    /// Never transmits `0x3A` to legacy `<= v0.1.26` hosts (`!support_chat_supported`).
    pub fn send_support_chat(&self, msg: SupportChatMessagePayload) -> Result<(), String> {
        if !self.support_chat_supported.load(Ordering::Acquire) {
            return Err(
                "Remote host does not support Host ↔ Client chat (upgrade VersyxDesk Host to v0.1.27+)."
                    .into(),
            );
        }
        let clean = msg.validated()?;
        self.tx
            .send(NativeOutbound::SupportChatMessage(clean))
            .map_err(|_| "Native transport disconnected.".to_string())
    }

    pub fn request_keyframe(&self) {
        let _ = self.tx.send(NativeOutbound::RequestKeyframe);
    }

    pub fn send_file(&self, filename: String, data: Vec<u8>) {
        let _ = self.tx.send(NativeOutbound::FileUpload { filename, data });
    }

    pub fn set_audio_enabled(&self, enabled: bool) {
        let _ = self.tx.send(NativeOutbound::SetAudio(enabled));
    }

    /// Queries the Versyx Native host's Win32 `IUIAutomation` tree (`0x29` / `0x1A`).
    /// Never transmits `0x29` to legacy `<= v0.1.8` hosts that did not advertise capability.
    pub async fn inspect_ui(
        &self,
        mut req: UiTreeRequestPayload,
        timeout: Duration,
    ) -> Result<UiTreeResponsePayload, String> {
        if !self.ui_automation_supported.load(Ordering::Acquire) {
            return Err(
                "Remote host does not support native UI Automation (upgrade VersyxDesk-Host to v0.1.9+)."
                    .into(),
            );
        }
        let req_id = self.next_ui_req_id.fetch_add(1, Ordering::Relaxed);
        let (resp_tx, resp_rx) = oneshot::channel();
        {
            let mut map = self
                .pending_ui_reqs
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if map.len() >= MAX_PENDING_UI_TREE_REQUESTS {
                return Err("Too many concurrent UI inspection requests in flight.".into());
            }
            map.insert(req_id, resp_tx);
        }
        let _guard = PendingUiReqGuard {
            map: self.pending_ui_reqs.clone(),
            request_id: req_id,
        };
        req.request_id = req_id;
        let clean_req = req.sanitized();
        if self.tx.send(NativeOutbound::UiTreeRequest(clean_req)).is_err() {
            return Err("Versyx Native connection is closed.".into());
        }
        match tokio::time::timeout(timeout, resp_rx).await {
            Ok(Ok(resp)) => Ok(resp),
            Ok(Err(_)) => Err("Versyx Native connection closed before UI tree response arrived.".into()),
            Err(_) => Err(format!(
                "Timed out waiting for host UI tree response ({} ms).",
                timeout.as_millis()
            )),
        }
    }

    /// Requests a pinned official GitHub Release self-update on the remote host (`0x2A`).
    /// Never transmits `0x2A` to legacy `<= v0.1.9` hosts that did not advertise capability.
    pub fn request_host_update(&self, target_version: Option<String>) -> Result<(), String> {
        if !self.remote_update_supported.load(Ordering::Acquire) {
            return Err(
                "Remote host does not support 1-click remote updates (upgrade VersyxDesk-Host to v0.1.10+)."
                    .into(),
            );
        }
        let validated = HostUpdateRequestPayload { target_version }.validated()?;
        self.tx
            .send(NativeOutbound::HostUpdateRequest(validated))
            .map_err(|_| "Versyx Native connection is closed.".to_string())
    }

    pub fn file_transfer_v2_capabilities(&self) -> (bool, u64) {
        let supported = self.file_transfer_v2_supported.load(Ordering::Acquire);
        let max_bytes = if supported {
            self.max_chunked_file_bytes.load(Ordering::Acquire)
        } else {
            0
        };
        (supported, max_bytes)
    }

    /// Lists regular files inside the remote host's `VersyxDesk Transfers` directory (`0x2D` / `0x1D`).
    pub async fn list_remote_files(
        &self,
        timeout: Duration,
    ) -> Result<FileListResponsePayload, String> {
        if !self.file_transfer_v2_supported.load(Ordering::Acquire) {
            return Err(
                "Remote host does not support remote transfer browsing (upgrade VersyxDesk-Host to v0.1.16+)."
                    .into(),
            );
        }
        let req_id = self.next_file_list_req_id.fetch_add(1, Ordering::Relaxed);
        let (resp_tx, resp_rx) = oneshot::channel();
        {
            let mut map = self
                .pending_file_list_reqs
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if map.len() >= MAX_PENDING_FILE_LIST_REQUESTS {
                return Err("Too many concurrent remote file list requests in flight.".into());
            }
            map.insert(req_id, resp_tx);
        }
        let _guard = PendingFileListReqGuard {
            map: self.pending_file_list_reqs.clone(),
            request_id: req_id,
        };
        if self
            .tx
            .send(NativeOutbound::FileListRequest(FileListRequestPayload {
                request_id: req_id,
            }))
            .is_err()
        {
            return Err("Versyx Native connection is closed.".into());
        }
        match tokio::time::timeout(timeout, resp_rx).await {
            Ok(Ok(resp)) => Ok(resp),
            Ok(Err(_)) => Err("Versyx Native connection closed before file list arrived.".into()),
            Err(_) => Err(format!(
                "Timed out waiting for remote file list ({} ms).",
                timeout.as_millis()
            )),
        }
    }

    /// Registers a bounded per-transfer sink to receive `0x1E FileChunkData` and `0x1F FileTransferEvent`.
    pub fn register_transfer_sink(
        &self,
        transfer_id: u64,
    ) -> Result<(mpsc::Receiver<FileTransferWireMessage>, TransferSinkGuard), String> {
        let mut map = self
            .active_transfer_sinks
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if map.len() >= MAX_CONCURRENT_FILE_TRANSFERS * 2 {
            return Err("Too many active chunked file transfers in flight.".into());
        }
        if map.contains_key(&transfer_id) {
            return Err(format!("Duplicate transfer_id {transfer_id}."));
        }
        let (tx, rx) = mpsc::channel(CLIENT_TRANSFER_SINK_CAPACITY);
        map.insert(transfer_id, tx);
        Ok((
            rx,
            TransferSinkGuard {
                map: self.active_transfer_sinks.clone(),
                transfer_id,
            },
        ))
    }

    pub fn send_file_transfer_begin(&self, mut req: FileTransferBeginPayload) -> Result<(), String> {
        if !self.file_transfer_v2_supported.load(Ordering::Acquire) {
            return Err(
                "Remote host does not support chunked bidirectional file transfers (upgrade VersyxDesk-Host to v0.1.16+)."
                    .into(),
            );
        }
        // Strict legacy <= v0.1.27 compatibility: refuse recursive/custom-dir transfers on older
        // hosts and strip resume fields so older hosts receive clean legacy v2 JSON.
        if !self.file_browser_supported.load(Ordering::Acquire) {
            if req.relative_path.is_some() || req.remote_dir.is_some() {
                return Err(
                    "Recursive folder & remote directory transfers require VersyxDesk Host v0.1.28+."
                        .into(),
                );
            }
            req.resume_key = None;
            req.resume_offset = None;
            req.resume_prefix_sha256 = None;
        }
        let clean = req.validated()?;
        self.tx
            .send(NativeOutbound::FileTransferBegin(clean))
            .map_err(|_| "Versyx Native connection is closed.".to_string())
    }

    pub fn remote_shell_supported(&self) -> bool {
        self.remote_shell_supported.load(Ordering::Acquire)
    }

    pub fn file_browser_supported(&self) -> bool {
        self.file_browser_supported.load(Ordering::Acquire)
    }

    /// Sends a ConPTY remote shell control packet (`0x3B ShellControl`) to a `v0.1.28+` host.
    /// Never transmits `0x3B` to legacy `<= v0.1.27` hosts (`!remote_shell_supported`).
    pub fn send_shell_control(&self, ctrl: ShellControlPayload) -> Result<(), String> {
        if !self.remote_shell_supported.load(Ordering::Acquire) {
            return Err(
                "Remote host does not support interactive ConPTY shell (upgrade VersyxDesk Host to v0.1.28+ or use an Owner token)."
                    .into(),
            );
        }
        let clean = ctrl.validated()?;
        self.tx
            .send(NativeOutbound::ShellControl(clean))
            .map_err(|_| "Versyx Native connection is closed.".to_string())
    }

    /// Sends interactive VT/UTF-8 shell stdin bytes (`0x3C ShellInput`) non-blockingly.
    /// Prioritized strictly below interactive mouse/key/control and above 2 GiB file chunks.
    pub fn send_shell_input(&self, shell_id: u32, data: Vec<u8>) -> Result<(), String> {
        if !self.remote_shell_supported.load(Ordering::Acquire) {
            return Err("Remote shell is not supported on this connection.".into());
        }
        if shell_id == 0 || data.is_empty() || data.len() > MAX_SHELL_IO_BYTES {
            return Err("Invalid shell input chunk size or shell_id.".into());
        }
        self.shell_in_tx
            .try_send(ShellIoPayload { shell_id, data })
            .map_err(|err| match err {
                mpsc::error::TrySendError::Full(_) => {
                    "Remote shell input queue is full; wait a moment and try again.".into()
                }
                mpsc::error::TrySendError::Closed(_) => {
                    "Versyx Native connection is closed.".into()
                }
            })
    }

    /// Sends VT/UTF-8 shell stdin bytes (`0x3C ShellInput`) with async backpressure (for large
    /// multi-chunk clipboard pastes, capped at 1 MiB). Callers should serialize concurrent
    /// multi-chunk pastes targeting the same `shell_id` so chunks do not interleave.
    pub async fn send_shell_input_async(&self, shell_id: u32, data: Vec<u8>) -> Result<(), String> {
        const MAX_SHELL_PASTE_BYTES: usize = 1024 * 1024;
        if !self.remote_shell_supported.load(Ordering::Acquire) {
            return Err("Remote shell is not supported on this connection.".into());
        }
        if shell_id == 0 {
            return Err("Invalid shell_id for remote shell input.".into());
        }
        if data.is_empty() {
            return Ok(());
        }
        if data.len() > MAX_SHELL_PASTE_BYTES {
            return Err(format!(
                "Remote shell paste exceeds maximum size of {} KiB.",
                MAX_SHELL_PASTE_BYTES / 1024
            ));
        }
        for chunk in data.chunks(MAX_SHELL_IO_BYTES) {
            self.shell_in_tx
                .send(ShellIoPayload {
                    shell_id,
                    data: chunk.to_vec(),
                })
                .await
                .map_err(|_| "Versyx Native connection is closed.".to_string())?;
        }
        Ok(())
    }

    /// Sends a Remote File Browser or recursive `WalkFolder` request (`0x3D` / `0x4B`) to a
    /// `v0.1.28+` host. Never transmits `0x3D` to legacy `<= v0.1.27` hosts.
    pub async fn request_file_browser(
        &self,
        op: FileBrowserOp,
        timeout: Duration,
    ) -> Result<FileBrowserResponsePayload, String> {
        if !self.file_browser_supported.load(Ordering::Acquire) {
            return Err(
                "Remote host does not support Remote File Browser / recursive folder walking (upgrade VersyxDesk Host to v0.1.28+)."
                    .into(),
            );
        }
        let request_id = self
            .next_file_browser_req_id
            .fetch_add(1, Ordering::Relaxed);
        let validated = FileBrowserRequestPayload { request_id, op }.validated()?;
        let (resp_tx, resp_rx) = oneshot::channel();
        {
            let mut map = self
                .pending_file_browser_reqs
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if map.len() >= MAX_PENDING_FILE_BROWSER_REQUESTS {
                return Err("Too many concurrent remote file browser requests in flight.".into());
            }
            map.insert(request_id, resp_tx);
        }
        let _guard = PendingFileBrowserReqGuard {
            map: self.pending_file_browser_reqs.clone(),
            request_id,
        };
        if self
            .tx
            .send(NativeOutbound::FileBrowserRequest(validated))
            .is_err()
        {
            return Err("Versyx Native connection is closed.".into());
        }
        match tokio::time::timeout(timeout, resp_rx).await {
            Ok(Ok(resp)) => Ok(resp),
            Ok(Err(_)) => {
                Err("Versyx Native connection closed before file browser response arrived.".into())
            }
            Err(_) => Err(format!(
                "Timed out waiting for remote file browser response ({} ms).",
                timeout.as_millis()
            )),
        }
    }

    /// Sends a single upload chunk onto the lowest-priority bounded bulk queue (applies async
    /// backpressure so multi-GB uploads keep RAM flat and never starve mouse/keyboard input).
    pub async fn send_file_chunk_upload(&self, chunk: FileChunkPayload) -> Result<(), String> {
        if !self.file_transfer_v2_supported.load(Ordering::Acquire) {
            return Err("Chunked file transfers are not supported by this host.".into());
        }
        self.bulk_tx
            .send(chunk)
            .await
            .map_err(|_| "Versyx Native connection is closed.".to_string())
    }

    pub fn send_file_transfer_cancel(
        &self,
        transfer_id: u64,
        reason: Option<String>,
    ) -> Result<(), String> {
        if !self.file_transfer_v2_supported.load(Ordering::Acquire) {
            return Ok(());
        }
        let payload = FileTransferCancelPayload {
            transfer_id,
            reason,
        }
        .sanitized();
        self.tx
            .send(NativeOutbound::FileTransferCancel(payload))
            .map_err(|_| "Versyx Native connection is closed.".to_string())
    }

    /// Sends a human-confirmed `0x31 PowerActionRequest` to the host and awaits `0x40 PowerActionResult`.
    /// Never transmits `0x31` on legacy `<= v0.1.15` hosts (`!power_actions_supported`).
    pub async fn request_power_action(
        &self,
        action: PowerActionKind,
        timeout: Duration,
    ) -> Result<PowerActionResultPayload, String> {
        if !self.power_actions_supported.load(Ordering::Acquire) {
            return Err(
                "Remote host does not support remote power actions (upgrade VersyxDesk-Host to v0.1.16+)."
                    .into(),
            );
        }
        let request_id = self.next_power_req_id.fetch_add(1, Ordering::Relaxed);
        let (resp_tx, resp_rx) = oneshot::channel();
        {
            let mut map = self
                .pending_power_reqs
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if map.len() >= MAX_PENDING_POWER_REQUESTS {
                return Err("A remote power action request is already in progress.".into());
            }
            map.insert(request_id, resp_tx);
        }
        let _guard = PendingPowerReqGuard {
            map: self.pending_power_reqs.clone(),
            request_id,
        };
        self.tx
            .send(NativeOutbound::PowerActionRequest(PowerActionRequestPayload {
                request_id,
                action,
            }))
            .map_err(|_| "Versyx Native connection is closed.".to_string())?;
        match tokio::time::timeout(timeout, resp_rx).await {
            Ok(Ok(res)) => Ok(res),
            Ok(Err(_)) => Err("Connection closed while awaiting remote power action result.".into()),
            Err(_) => Err("Timed out waiting for remote power action confirmation.".into()),
        }
    }

    /// Sends a human-initiated dynamic display mode/DPI request (`0x32`) to a `v0.1.17+` host.
    /// Returns `(wire_seq, response)` so callers never let a late-waking oneshot reply overwrite
    /// a newer unsolicited host rollback/restore event.
    /// Legacy hosts (`<= v0.1.16`) never receive `0x32` and return a clear upgrade message.
    pub async fn request_display_mode(
        &self,
        op: DisplayModeOp,
        timeout: Duration,
    ) -> Result<(u64, DisplayModeResponsePayload), String> {
        if !self.display_resize_supported.load(Ordering::Acquire) {
            return Err(
                "Remote host does not support dynamic display resizing (upgrade VersyxDesk Host to v0.1.17+)."
                    .into(),
            );
        }
        let request_id = self.next_display_req_id.fetch_add(1, Ordering::Relaxed);
        let validated = DisplayModeRequestPayload { request_id, op }.validated()?;
        let (resp_tx, resp_rx) = oneshot::channel();
        {
            let mut map = self
                .pending_display_reqs
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if map.len() >= MAX_PENDING_DISPLAY_REQUESTS {
                return Err("Too many concurrent display mode requests in flight.".into());
            }
            map.insert(request_id, resp_tx);
        }
        let _guard = PendingDisplayReqGuard {
            map: self.pending_display_reqs.clone(),
            request_id,
        };
        self.tx
            .send(NativeOutbound::DisplayModeRequest(validated))
            .map_err(|_| "Versyx Native connection is closed.".to_string())?;
        match tokio::time::timeout(timeout, resp_rx).await {
            Ok(Ok(res)) => Ok(res),
            Ok(Err(_)) => Err("Connection closed while awaiting display mode response.".into()),
            Err(_) => Err("Timed out waiting for remote display mode response.".into()),
        }
    }

    /// Toggles Privacy Curtain Mode (`0x33`) on a `v0.1.17+` Versyx Native host.
    /// Legacy hosts (`<= v0.1.16`) never receive `0x33`.
    pub fn set_privacy_curtain(
        &self,
        enabled: bool,
        lock_local_input: bool,
    ) -> Result<(), String> {
        if !self.privacy_curtain_supported.load(Ordering::Acquire) {
            return Err(
                "Remote host does not support Privacy Curtain Mode (upgrade VersyxDesk Host to v0.1.17+)."
                    .into(),
            );
        }
        self.tx
            .send(NativeOutbound::PrivacyCurtainRequest(
                PrivacyCurtainRequestPayload {
                    enabled,
                    lock_local_input: enabled && lock_local_input,
                },
            ))
            .map_err(|_| "Versyx Native connection is closed.".to_string())
    }

    /// Updates the session's adaptive video codec mode, bitrate ceiling, and lossless text
    /// refinement setting (`0x34 VideoCodecConfig`). Legacy hosts (`<= v0.1.16`) never receive `0x34`.
    pub fn set_video_codec_config(&self, config: VideoCodecConfigPayload) -> Result<(), String> {
        if !self.video_codec_supported.load(Ordering::Acquire) {
            return Err(
                "Remote host does not support adaptive H.264/HEVC video streaming (upgrade VersyxDesk Host to v0.1.17+)."
                    .into(),
            );
        }
        self.tx
            .send(NativeOutbound::VideoCodecConfig(config.sanitized()))
            .map_err(|_| "Versyx Native connection is closed.".to_string())
    }

    /// Queries or focuses top-level windows on a Versyx Native `v0.1.24+` host (`0x35` / `0x46`).
    /// Never transmits `0x35` to legacy hosts that did not advertise `window_control_supported`.
    pub async fn request_window_control(
        &self,
        mut req: WindowControlRequestPayload,
        timeout: Duration,
    ) -> Result<WindowControlResponsePayload, String> {
        if !self.window_control_supported.load(Ordering::Acquire) {
            return Err(
                "Remote host does not support native Window Control (upgrade VersyxDesk-Host to v0.1.24+)."
                    .into(),
            );
        }
        let req_id = self
            .next_window_control_req_id
            .fetch_add(1, Ordering::Relaxed);
        req.request_id = req_id;
        let validated = req.validated()?;
        let (resp_tx, resp_rx) = oneshot::channel();
        {
            let mut map = self
                .pending_window_control_reqs
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if map.len() >= MAX_PENDING_WINDOW_CONTROL_REQUESTS {
                return Err("Too many concurrent window control requests in flight.".into());
            }
            map.insert(req_id, resp_tx);
        }
        let _guard = PendingWindowControlReqGuard {
            map: self.pending_window_control_reqs.clone(),
            request_id: req_id,
        };
        if self
            .tx
            .send(NativeOutbound::WindowControlRequest(validated))
            .is_err()
        {
            return Err("Versyx Native connection is closed.".into());
        }
        match tokio::time::timeout(timeout, resp_rx).await {
            Ok(Ok(resp)) => Ok(resp),
            Ok(Err(_)) => {
                Err("Versyx Native connection closed before window control response arrived.".into())
            }
            Err(_) => Err(format!(
                "Timed out waiting for host window control response ({} ms).",
                timeout.as_millis()
            )),
        }
    }

    /// Signals an OS network path transition (e.g. Wi-Fi ↔ 5G) so an active QUIC connection
    /// attempts immediate RFC 9000 socket migration and probes liveness within 2 s instead of
    /// waiting for the 30 s keepalive timeout.
    pub fn notify_network_changed(&self) {
        self.network_changed_tx.send_modify(|seq| {
            *seq = seq.wrapping_add(1);
        });
    }

    pub fn close(&self) {
        let _ = self.shutdown_tx.send(true);
        let _ = self.tx.send(NativeOutbound::Close);
    }

    /// Blocks the calling non-Tokio (or multi-thread) OS thread up to `timeout` waiting for the
    /// transport task to finish flushing TLS `close_notify` / QUIC `CONNECTION_CLOSE`.
    pub fn wait_closed_blocking(&self, timeout: Duration) -> bool {
        let (lock, cvar) = &*self.closed_sync;
        let Ok(mut done) = lock.lock() else {
            return false;
        };
        if *done {
            return true;
        }
        let deadline = Instant::now() + timeout;
        while !*done {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return false;
            }
            match cvar.wait_timeout(done, remaining) {
                Ok((guard, _)) => done = guard,
                Err(poisoned) => {
                    done = poisoned.into_inner().0;
                }
            }
        }
        true
    }

    /// Asynchronously waits up to `timeout` for the transport task to finish flushing TLS
    /// `close_notify` / QUIC `CONNECTION_CLOSE`.
    pub async fn wait_closed_async(&self, timeout: Duration) -> bool {
        let mut rx = self.closed_rx.clone();
        if *rx.borrow() {
            return true;
        }
        tokio::time::timeout(timeout, async move {
            loop {
                if *rx.borrow_and_update() {
                    return true;
                }
                if rx.changed().await.is_err() {
                    return true;
                }
            }
        })
        .await
        .unwrap_or(false)
    }
}

/// RAII signal fired when the `connect_direct_native_full` transport finishes (or on task
/// cancellation/panic) so shutdown waiters never stall behind a full UI event channel.
struct SignalClosedOnDrop {
    closed_tx: watch::Sender<bool>,
    closed_sync: Arc<(Mutex<bool>, Condvar)>,
    signaled: bool,
}

impl SignalClosedOnDrop {
    fn signal(&mut self) {
        if self.signaled {
            return;
        }
        self.signaled = true;
        let _ = self.closed_tx.send(true);
        let (lock, cvar) = &*self.closed_sync;
        let mut done = lock.lock().unwrap_or_else(|e| e.into_inner());
        *done = true;
        cvar.notify_all();
    }
}

impl Drop for SignalClosedOnDrop {
    fn drop(&mut self) {
        self.signal();
    }
}

pub fn connect_direct_native(
    host: HostConfig,
) -> (DirectNativeHandle, mpsc::Receiver<DirectNativeEvent>) {
    // No audio sink is attached on this convenience entrypoint, so keep remote audio off (0% host overhead).
    connect_direct_native_with_sinks(host, false, None, None)
}

pub fn connect_direct_native_with_audio(
    host: HostConfig,
    initial_audio_enabled: bool,
    audio_sink: Option<AudioSinkSlot>,
) -> (DirectNativeHandle, mpsc::Receiver<DirectNativeEvent>) {
    connect_direct_native_with_sinks(host, initial_audio_enabled, audio_sink, None)
}

pub fn connect_direct_native_with_sinks(
    host: HostConfig,
    initial_audio_enabled: bool,
    audio_sink: Option<AudioSinkSlot>,
    cursor_sink: Option<CursorSinkSlot>,
) -> (DirectNativeHandle, mpsc::Receiver<DirectNativeEvent>) {
    connect_direct_native_with_taps(host, initial_audio_enabled, audio_sink, cursor_sink, None)
}

pub fn connect_direct_native_with_taps(
    host: HostConfig,
    initial_audio_enabled: bool,
    audio_sink: Option<AudioSinkSlot>,
    cursor_sink: Option<CursorSinkSlot>,
    recording_tap: Option<RecordingTapSlot>,
) -> (DirectNativeHandle, mpsc::Receiver<DirectNativeEvent>) {
    connect_direct_native_full(
        host,
        initial_audio_enabled,
        audio_sink,
        cursor_sink,
        recording_tap,
        None,
    )
}

pub fn connect_direct_native_full(
    host: HostConfig,
    initial_audio_enabled: bool,
    audio_sink: Option<AudioSinkSlot>,
    cursor_sink: Option<CursorSinkSlot>,
    recording_tap: Option<RecordingTapSlot>,
    shell_sink: Option<ShellSinkSlot>,
) -> (DirectNativeHandle, mpsc::Receiver<DirectNativeEvent>) {
    connect_direct_native_with_options(
        host,
        initial_audio_enabled,
        audio_sink,
        cursor_sink,
        recording_tap,
        shell_sink,
        NativeClientOptions::default(),
    )
}

pub fn connect_direct_native_with_options(
    host: HostConfig,
    initial_audio_enabled: bool,
    audio_sink: Option<AudioSinkSlot>,
    cursor_sink: Option<CursorSinkSlot>,
    recording_tap: Option<RecordingTapSlot>,
    shell_sink: Option<ShellSinkSlot>,
    options: NativeClientOptions,
) -> (DirectNativeHandle, mpsc::Receiver<DirectNativeEvent>) {
    let (ev_tx, ev_rx) = mpsc::channel(NATIVE_EVENT_CHANNEL_CAPACITY);
    let (out_tx, out_rx) = mpsc::unbounded_channel();
    let (input_tx, input_rx) = mpsc::unbounded_channel();
    let (shell_in_tx, shell_in_rx) = mpsc::channel(CLIENT_SHELL_IN_QUEUE_CAPACITY);
    let (bulk_tx, bulk_rx) = mpsc::channel(CLIENT_BULK_CHUNK_QUEUE_CAPACITY);
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let (network_changed_tx, network_changed_rx) = watch::channel(0u64);
    let (closed_tx, closed_rx) = watch::channel(false);
    let closed_sync = Arc::new((Mutex::new(false), Condvar::new()));
    let ui_automation_supported = Arc::new(AtomicBool::new(false));
    let remote_update_supported = Arc::new(AtomicBool::new(false));
    let file_transfer_v2_supported = Arc::new(AtomicBool::new(false));
    let max_chunked_file_bytes = Arc::new(AtomicU64::new(0));
    let power_actions_supported = Arc::new(AtomicBool::new(false));
    let display_resize_supported = Arc::new(AtomicBool::new(false));
    let privacy_curtain_supported = Arc::new(AtomicBool::new(false));
    let video_codec_supported = Arc::new(AtomicBool::new(false));
    let window_control_supported = Arc::new(AtomicBool::new(false));
    let relative_mouse_supported = Arc::new(AtomicBool::new(false));
    let pen_input_supported = Arc::new(AtomicBool::new(false));
    let precision_gesture_supported = Arc::new(AtomicBool::new(false));
    let annotations_supported = Arc::new(AtomicBool::new(false));
    let support_chat_supported = Arc::new(AtomicBool::new(false));
    let remote_shell_supported = Arc::new(AtomicBool::new(false));
    let file_browser_supported = Arc::new(AtomicBool::new(false));
    let touch_input_supported = Arc::new(AtomicBool::new(false));
    let gamepad_supported = Arc::new(AtomicBool::new(false));
    let mobile_abr_supported = Arc::new(AtomicBool::new(false));
    let next_ui_req_id = Arc::new(AtomicU64::new(1));
    let pending_ui_reqs: PendingUiReqMap = Arc::new(Mutex::new(HashMap::new()));
    let next_window_control_req_id = Arc::new(AtomicU64::new(1));
    let pending_window_control_reqs: PendingWindowControlReqMap =
        Arc::new(Mutex::new(HashMap::new()));
    let next_file_list_req_id = Arc::new(AtomicU64::new(1));
    let pending_file_list_reqs: PendingFileListReqMap = Arc::new(Mutex::new(HashMap::new()));
    let next_file_browser_req_id = Arc::new(AtomicU64::new(1));
    let pending_file_browser_reqs: PendingFileBrowserReqMap =
        Arc::new(Mutex::new(HashMap::new()));
    let next_power_req_id = Arc::new(AtomicU64::new(1));
    let pending_power_reqs: PendingPowerReqMap = Arc::new(Mutex::new(HashMap::new()));
    let next_display_req_id = Arc::new(AtomicU64::new(1));
    let pending_display_reqs: PendingDisplayReqMap = Arc::new(Mutex::new(HashMap::new()));
    let active_transfer_sinks: TransferSinkMap = Arc::new(Mutex::new(HashMap::new()));

    let loop_ui_supported = ui_automation_supported.clone();
    let loop_remote_update_supported = remote_update_supported.clone();
    let loop_ft2_supported = file_transfer_v2_supported.clone();
    let loop_max_chunked = max_chunked_file_bytes.clone();
    let loop_power_supported = power_actions_supported.clone();
    let loop_display_supported = display_resize_supported.clone();
    let loop_curtain_supported = privacy_curtain_supported.clone();
    let loop_video_supported = video_codec_supported.clone();
    let loop_window_control_supported = window_control_supported.clone();
    let loop_relative_mouse_supported = relative_mouse_supported.clone();
    let loop_pen_input_supported = pen_input_supported.clone();
    let loop_precision_gesture_supported = precision_gesture_supported.clone();
    let loop_annotations_supported = annotations_supported.clone();
    let loop_support_chat_supported = support_chat_supported.clone();
    let loop_remote_shell_supported = remote_shell_supported.clone();
    let loop_file_browser_supported = file_browser_supported.clone();
    let loop_touch_input_supported = touch_input_supported.clone();
    let loop_gamepad_supported = gamepad_supported.clone();
    let loop_mobile_abr_supported = mobile_abr_supported.clone();
    let loop_out_tx = out_tx.clone();
    let loop_pending_ui = pending_ui_reqs.clone();
    let loop_pending_window_control = pending_window_control_reqs.clone();
    let loop_pending_file_list = pending_file_list_reqs.clone();
    let loop_pending_file_browser = pending_file_browser_reqs.clone();
    let loop_pending_power = pending_power_reqs.clone();
    let loop_pending_display = pending_display_reqs.clone();
    let loop_transfer_sinks = active_transfer_sinks.clone();
    let loop_closed_sync = closed_sync.clone();
    tokio::spawn(async move {
        let mut closed_guard = SignalClosedOnDrop {
            closed_tx,
            closed_sync: loop_closed_sync,
            signaled: false,
        };
        let loop_res = run_direct_native_loop(
            host,
            initial_audio_enabled,
            audio_sink,
            cursor_sink,
            recording_tap,
            shell_sink,
            options,
            ev_tx.clone(),
            out_rx,
            input_rx,
            shell_in_rx,
            bulk_rx,
            shutdown_rx,
            network_changed_rx,
            loop_ui_supported.clone(),
            loop_remote_update_supported.clone(),
            loop_ft2_supported.clone(),
            loop_max_chunked.clone(),
            loop_power_supported.clone(),
            loop_display_supported.clone(),
            loop_curtain_supported.clone(),
            loop_video_supported.clone(),
            loop_window_control_supported.clone(),
            loop_relative_mouse_supported.clone(),
            loop_pen_input_supported.clone(),
            loop_precision_gesture_supported.clone(),
            loop_annotations_supported.clone(),
            loop_support_chat_supported.clone(),
            loop_remote_shell_supported.clone(),
            loop_file_browser_supported.clone(),
            loop_touch_input_supported.clone(),
            loop_gamepad_supported.clone(),
            loop_mobile_abr_supported.clone(),
            loop_out_tx.clone(),
            loop_pending_ui.clone(),
            loop_pending_window_control.clone(),
            loop_pending_file_list.clone(),
            loop_pending_file_browser.clone(),
            loop_pending_power.clone(),
            loop_pending_display.clone(),
            loop_transfer_sinks.clone(),
        )
        .await;
        // Transport I/O (including TLS close_notify / QUIC CONNECTION_CLOSE drain) is now complete;
        // wake shutdown waiters immediately so a full UI `ev_tx` channel can never stall app exit.
        closed_guard.signal();
        if let Err(err) = loop_res {
            let _ = ev_tx.send(DirectNativeEvent::Error(err)).await;
        }
        // Mark negotiated capabilities unsupported and wake any in-flight queries/transfers immediately on disconnect.
        loop_ui_supported.store(false, Ordering::Release);
        loop_remote_update_supported.store(false, Ordering::Release);
        loop_ft2_supported.store(false, Ordering::Release);
        loop_max_chunked.store(0, Ordering::Release);
        loop_power_supported.store(false, Ordering::Release);
        loop_display_supported.store(false, Ordering::Release);
        loop_curtain_supported.store(false, Ordering::Release);
        loop_video_supported.store(false, Ordering::Release);
        loop_window_control_supported.store(false, Ordering::Release);
        loop_relative_mouse_supported.store(false, Ordering::Release);
        loop_pen_input_supported.store(false, Ordering::Release);
        loop_precision_gesture_supported.store(false, Ordering::Release);
        loop_annotations_supported.store(false, Ordering::Release);
        loop_support_chat_supported.store(false, Ordering::Release);
        loop_remote_shell_supported.store(false, Ordering::Release);
        loop_file_browser_supported.store(false, Ordering::Release);
        loop_touch_input_supported.store(false, Ordering::Release);
        loop_gamepad_supported.store(false, Ordering::Release);
        loop_mobile_abr_supported.store(false, Ordering::Release);
        loop_pending_ui
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        loop_pending_window_control
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        loop_pending_file_list
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        loop_pending_file_browser
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        loop_pending_power
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        loop_pending_display
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        loop_transfer_sinks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        let _ = ev_tx.send(DirectNativeEvent::Closed).await;
    });

    (
        DirectNativeHandle {
            tx: out_tx,
            input_tx,
            shell_in_tx,
            bulk_tx,
            shutdown_tx,
            network_changed_tx,
            closed_rx,
            closed_sync,
            ui_automation_supported,
            remote_update_supported,
            file_transfer_v2_supported,
            max_chunked_file_bytes,
            power_actions_supported,
            display_resize_supported,
            privacy_curtain_supported,
            video_codec_supported,
            window_control_supported,
            relative_mouse_supported,
            pen_input_supported,
            precision_gesture_supported,
            annotations_supported,
            support_chat_supported,
            remote_shell_supported,
            file_browser_supported,
            touch_input_supported,
            gamepad_supported,
            mobile_abr_supported,
            next_ui_req_id,
            pending_ui_reqs,
            next_window_control_req_id,
            pending_window_control_reqs,
            next_file_list_req_id,
            pending_file_list_reqs,
            next_file_browser_req_id,
            pending_file_browser_reqs,
            next_power_req_id,
            pending_power_reqs,
            next_display_req_id,
            pending_display_reqs,
            active_transfer_sinks,
        },
        ev_rx,
    )
}

const QUIC_AUTO_STAGGER_DELAY: Duration = Duration::from_millis(150);
/// Minimum total handshake window granted to an in-flight QUIC attempt in `Auto` mode if TCP fails
/// quickly (e.g. TCP RST on a UDP-only firewall). Loopback targets use a tighter 250 ms budget so
/// dead local ports fail fast without stalling reconnect budgets; LAN/WAN targets get 850 ms so
/// DNS + 1-RTT QUIC handshakes complete reliably across UDP-only firewalls.
const QUIC_AUTO_MIN_GRACE_LOOPBACK_ON_TCP_ERR: Duration = Duration::from_millis(250);
const QUIC_AUTO_MIN_GRACE_REMOTE_ON_TCP_ERR: Duration = Duration::from_millis(850);

fn is_loopback_target(clean_host: &str) -> bool {
    if clean_host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    clean_host
        .parse::<IpAddr>()
        .is_ok_and(|ip| ip.is_loopback())
}

fn is_graceful_quic_close(conn: &QuicConnection) -> bool {
    matches!(
        conn.close_reason(),
        Some(QuicConnectionError::ApplicationClosed(ref frame))
            if frame.error_code == QuicVarInt::from_u32(QUIC_ERR_GRACEFUL_CLOSE)
    )
}

/// Resolves once a boolean `watch::Receiver` becomes `true` OR its `Sender` is dropped.
/// Prevents 100% CPU busy-spins in `biased;` `tokio::select!` loops if a handle is dropped
/// without explicitly sending `true`.
async fn wait_watch_true_or_closed(rx: &mut watch::Receiver<bool>) {
    loop {
        if *rx.borrow() || rx.changed().await.is_err() {
            return;
        }
    }
}

fn is_watch_true_or_closed(rx: &watch::Receiver<bool>) -> bool {
    *rx.borrow() || rx.has_changed().is_err()
}

struct ClientAbortOnDrop {
    handles: Vec<tokio::task::JoinHandle<()>>,
}

impl ClientAbortOnDrop {
    fn new() -> Self {
        Self {
            handles: Vec::new(),
        }
    }

    fn push(&mut self, handle: tokio::task::JoinHandle<()>) {
        self.handles.push(handle);
    }

    async fn abort_and_wait(&mut self) {
        for h in self.handles.drain(..) {
            h.abort();
            let _ = h.await;
        }
    }

    /// Waits up to `grace` total for tasks to exit cleanly (e.g. flushing stream FINs), then aborts
    /// and awaits any remaining unfinished tasks without detaching handles on timeout.
    async fn finish_or_abort(&mut self, grace: Duration) {
        let deadline = tokio::time::Instant::now() + grace;
        while !self.handles.is_empty() {
            let rem = deadline.saturating_duration_since(tokio::time::Instant::now());
            if rem.is_zero() {
                break;
            }
            if tokio::time::timeout(rem, &mut self.handles[0]).await.is_ok() {
                self.handles.swap_remove(0);
            } else {
                break;
            }
        }
        self.abort_and_wait().await;
    }
}

impl Drop for ClientAbortOnDrop {
    fn drop(&mut self) {
        for h in self.handles.drain(..) {
            h.abort();
        }
    }
}

struct QuicEndpointDropGuard {
    endpoint: Option<QuicEndpoint>,
}

impl QuicEndpointDropGuard {
    fn new(endpoint: Option<QuicEndpoint>) -> Self {
        Self { endpoint }
    }

    /// Explicitly closes the ephemeral client QUIC endpoint and drives it briefly so the UDP
    /// driver transmits `CONNECTION_CLOSE` before socket teardown (preventing 30s zombie sessions
    /// on the host after Disconnect or app exit).
    async fn close_and_drain(&mut self, timeout: Duration) {
        if let Some(ep) = self.endpoint.take() {
            ep.close(
                QuicVarInt::from_u32(QUIC_ERR_GRACEFUL_CLOSE),
                b"client closed",
            );
            let _ = tokio::time::timeout(timeout, ep.wait_idle()).await;
        }
    }
}

impl Drop for QuicEndpointDropGuard {
    fn drop(&mut self) {
        if let Some(ep) = self.endpoint.take() {
            ep.close(
                QuicVarInt::from_u32(QUIC_ERR_GRACEFUL_CLOSE),
                b"client closed",
            );
        }
    }
}

enum ClientNativeTransport {
    TcpTls {
        tls_stream: Box<tokio_rustls::client::TlsStream<TransportStream>>,
        cert_sha256: [u8; 32],
        kind: ActiveTransportKind,
    },
    Quic {
        endpoint: QuicEndpoint,
        conn: QuicConnection,
        cert_sha256: [u8; 32],
    },
}

enum ClientControlRead {
    Tcp(BufReader<tokio::io::ReadHalf<tokio_rustls::client::TlsStream<TransportStream>>>),
    Quic(BufReader<QuicRecvStream>),
}

impl ClientControlRead {
    async fn read_msg_with_limit(&mut self, max_bytes: usize) -> Result<NativeMessage, String> {
        match self {
            Self::Tcp(r) => read_native_message_with_limit(r, max_bytes).await,
            Self::Quic(r) => read_native_message_with_limit(r, max_bytes).await,
        }
    }
}

enum ClientControlWrite {
    Tcp(tokio::io::WriteHalf<tokio_rustls::client::TlsStream<TransportStream>>),
    Quic(QuicSendStream),
}

impl ClientControlWrite {
    async fn write_msg(&mut self, msg: &NativeMessage) -> Result<(), String> {
        match self {
            Self::Tcp(w) => write_native_message(w, msg).await,
            Self::Quic(w) => write_native_message(w, msg).await,
        }
    }

    async fn shutdown_graceful(&mut self) {
        match self {
            Self::Tcp(w) => {
                let _ = tokio::time::timeout(Duration::from_millis(200), w.shutdown()).await;
            }
            Self::Quic(w) => {
                let _ = w.finish();
            }
        }
    }
}

enum ClientInboundSource {
    Tcp(BufReader<tokio::io::ReadHalf<tokio_rustls::client::TlsStream<TransportStream>>>),
    Quic {
        ctrl_rx: mpsc::Receiver<(NativeMessage, usize)>,
        media_rx: mpsc::Receiver<(NativeMessage, usize)>,
        lane_err_rx: mpsc::Receiver<String>,
        pending_lane_err: Option<String>,
        ctrl_closed: bool,
        media_closed: bool,
        lane_err_closed: bool,
        _lane_tasks: ClientAbortOnDrop,
    },
}

impl ClientInboundSource {
    async fn next_message(&mut self) -> Result<Option<(NativeMessage, usize)>, String> {
        match self {
            Self::Tcp(reader) => {
                read_native_message_or_eof_with_size(reader, MAX_NATIVE_PACKET_BYTES).await
            }
            Self::Quic {
                ctrl_rx,
                media_rx,
                lane_err_rx,
                pending_lane_err,
                ctrl_closed,
                media_closed,
                lane_err_closed,
                ..
            } => loop {
                // Always drain already-buffered Control frames (especially `DisconnectNotice`!)
                // before surfacing any auxiliary lane error or stream teardown.
                if !*ctrl_closed
                    && let Ok(pair) = ctrl_rx.try_recv()
                {
                    return Ok(Some(pair));
                }
                if let Some(err) = pending_lane_err.take() {
                    return Err(err);
                }
                if *ctrl_closed {
                    if !*lane_err_closed {
                        if let Ok(err) = lane_err_rx.try_recv() {
                            return Err(err);
                        }
                        if let Ok(Some(err)) =
                            tokio::time::timeout(Duration::from_millis(50), lane_err_rx.recv())
                                .await
                        {
                            return Err(err);
                        }
                        *lane_err_closed = true;
                    }
                    return Ok(None);
                }
                tokio::select! {
                    biased;
                    ctrl_opt = ctrl_rx.recv() => {
                        match ctrl_opt {
                            Some(pair) => return Ok(Some(pair)),
                            None => *ctrl_closed = true,
                        }
                    }
                    err_opt = lane_err_rx.recv(), if !*lane_err_closed => {
                        match err_opt {
                            Some(err) => {
                                if !*ctrl_closed
                                    && let Ok(pair) = ctrl_rx.try_recv()
                                {
                                    *pending_lane_err = Some(err);
                                    return Ok(Some(pair));
                                }
                                return Err(err);
                            }
                            None => *lane_err_closed = true,
                        }
                    }
                    media_opt = media_rx.recv(), if !*media_closed => {
                        match media_opt {
                            Some(pair) => return Ok(Some(pair)),
                            None => *media_closed = true,
                        }
                    }
                }
            },
        }
    }
}

enum QuicClientCtrlItem {
    Message(Box<NativeMessage>),
    ClipboardImage(Arc<NativeClipboardImage>),
}

#[derive(Clone, Copy)]
struct OutboundCapabilityMask {
    audio: bool,
    clipboard_image: bool,
    ui_automation: bool,
    remote_update: bool,
    multi_monitor: bool,
    file_transfer_v2: bool,
    power_actions: bool,
    display_resize: bool,
    privacy_curtain: bool,
    video_codec: bool,
    window_control: bool,
    relative_mouse: bool,
    pen_input: bool,
    precision_gesture: bool,
    annotations: bool,
    support_chat: bool,
    remote_shell_and_owner: bool,
    file_browser: bool,
    touch_input: bool,
    gamepad_and_owner: bool,
    mobile_abr: bool,
}

enum ConvertedOutbound {
    Message(Box<NativeMessage>),
    ClipboardImage(Arc<NativeClipboardImage>),
    Skip,
    Close,
}

#[derive(Debug, Default, Clone, Copy)]
struct CoalesceInputState {
    last_abs_button_mask: u8,
    last_mon_button_mask: Option<(u32, u8)>,
    last_rel_button_mask: u8,
}

fn is_pure_move_touch_frame(ev: &TouchEventPayload) -> bool {
    !ev.contacts.is_empty() && ev.contacts.iter().all(|c| c.phase == TouchPhase::Move)
}

fn touch_contact_ids_match(a: &TouchEventPayload, b: &TouchEventPayload) -> bool {
    a.monitor_index == b.monitor_index
        && a.contacts.len() == b.contacts.len()
        && a.contacts
            .iter()
            .zip(b.contacts.iter())
            .all(|(ca, cb)| ca.contact_id == cb.contact_id)
}

/// Coalesces consecutive high-frequency pointer/pen/pinch/touch/gamepad updates already queued
/// while preserving exact button transitions, touch/pen down/up edges, and any trailing command.
fn coalesce_native_outbound(
    mut cmd: NativeOutbound,
    out_rx: &mut mpsc::UnboundedReceiver<NativeOutbound>,
    state: CoalesceInputState,
) -> [Option<NativeOutbound>; 2] {
    let mut trailing_cmd: Option<NativeOutbound> = None;
    if let NativeOutbound::Mouse {
        button_mask: mask0,
        wheel_delta_y: 0,
        wheel_delta_x: 0,
        ..
    } = cmd
        && mask0 == state.last_abs_button_mask
    {
        while let Ok(next_cmd) = out_rx.try_recv() {
            if let NativeOutbound::Mouse {
                button_mask: m2,
                wheel_delta_y: 0,
                wheel_delta_x: 0,
                ..
            } = next_cmd
                && m2 == mask0
            {
                cmd = next_cmd;
                continue;
            }
            trailing_cmd = Some(next_cmd);
            break;
        }
    } else if let NativeOutbound::MonitorMouse {
        monitor_index: mon0,
        button_mask: mask0,
        wheel_delta_y: 0,
        wheel_delta_x: 0,
        ..
    } = cmd
        && state.last_mon_button_mask == Some((mon0, mask0))
    {
        while let Ok(next_cmd) = out_rx.try_recv() {
            if let NativeOutbound::MonitorMouse {
                monitor_index: mon2,
                button_mask: m2,
                wheel_delta_y: 0,
                wheel_delta_x: 0,
                ..
            } = next_cmd
                && mon2 == mon0
                && m2 == mask0
            {
                cmd = next_cmd;
                continue;
            }
            trailing_cmd = Some(next_cmd);
            break;
        }
    } else if let NativeOutbound::RelativeMouse {
        dx: mut acc_dx,
        dy: mut acc_dy,
        button_mask: mask0,
        wheel_delta_y: 0,
        wheel_delta_x: 0,
    } = cmd
        && mask0 == state.last_rel_button_mask
    {
        while let Ok(next_cmd) = out_rx.try_recv() {
            if let NativeOutbound::RelativeMouse {
                dx: dx2,
                dy: dy2,
                button_mask: m2,
                wheel_delta_y: 0,
                wheel_delta_x: 0,
            } = next_cmd
                && m2 == mask0
            {
                let (nx, ny) = coalesce_relative_mouse_deltas(acc_dx, acc_dy, dx2, dy2);
                acc_dx = nx;
                acc_dy = ny;
                continue;
            }
            trailing_cmd = Some(next_cmd);
            break;
        }
        cmd = NativeOutbound::RelativeMouse {
            dx: acc_dx,
            dy: acc_dy,
            button_mask: mask0,
            wheel_delta_y: 0,
            wheel_delta_x: 0,
        };
    } else if let NativeOutbound::PenEvent(ref pe0) = cmd
        && matches!(pe0.phase, PenPhase::HoverMove | PenPhase::Move)
    {
        let phase0 = pe0.phase;
        let mon0 = pe0.monitor_index;
        let flags0 = pe0.pen_flags;
        while let Ok(next_cmd) = out_rx.try_recv() {
            if let NativeOutbound::PenEvent(pe2) = next_cmd
                && pe2.phase == phase0
                && pe2.monitor_index == mon0
                && pe2.pen_flags == flags0
            {
                cmd = NativeOutbound::PenEvent(pe2);
                continue;
            }
            trailing_cmd = Some(next_cmd);
            break;
        }
    } else if let NativeOutbound::TouchEvent(ref te0) = cmd
        && is_pure_move_touch_frame(te0)
    {
        while let Ok(next_cmd) = out_rx.try_recv() {
            if let NativeOutbound::TouchEvent(ref te2) = next_cmd
                && is_pure_move_touch_frame(te2)
                && matches!(&cmd, NativeOutbound::TouchEvent(cur) if touch_contact_ids_match(cur, te2))
            {
                cmd = next_cmd;
                continue;
            }
            trailing_cmd = Some(next_cmd);
            break;
        }
    } else if let NativeOutbound::PinchGesture(mut pg0) = cmd
        && pg0.phase == PinchPhase::Update
    {
        while let Ok(next_cmd) = out_rx.try_recv() {
            if let NativeOutbound::PinchGesture(pg2) = next_cmd
                && pg2.phase == PinchPhase::Update
                && pg2.monitor_index == pg0.monitor_index
                && pg2.flags == pg0.flags
            {
                pg0.x = pg2.x;
                pg0.y = pg2.y;
                pg0.scale_delta_ppm =
                    coalesce_pinch_scale_ppm(pg0.scale_delta_ppm, pg2.scale_delta_ppm);
                continue;
            }
            trailing_cmd = Some(next_cmd);
            break;
        }
        cmd = NativeOutbound::PinchGesture(pg0);
    } else if let NativeOutbound::GamepadEvent(mut gp0) = cmd
        && gp0.connected
    {
        // Coalesce consecutive analog stick / trigger reports for the same slot & button state
        // while preserving exact button presses/releases and connect/unplug transitions.
        while let Ok(next_cmd) = out_rx.try_recv() {
            if let NativeOutbound::GamepadEvent(gp2) = next_cmd
                && gp2.connected
                && gp2.slot == gp0.slot
                && gp2.buttons == gp0.buttons
            {
                gp0 = gp2;
                continue;
            }
            trailing_cmd = Some(next_cmd);
            break;
        }
        cmd = NativeOutbound::GamepadEvent(gp0);
    }
    [Some(cmd), trailing_cmd]
}

fn convert_outbound_to_wire(
    item: NativeOutbound,
    caps: OutboundCapabilityMask,
    input_state: &mut CoalesceInputState,
    subscribed_list: &Arc<Mutex<Vec<u32>>>,
    subscribed_gen: &Arc<AtomicU64>,
    last_video_cfg: &Arc<Mutex<VideoCodecConfigPayload>>,
) -> ConvertedOutbound {
    let msg = match item {
        NativeOutbound::Mouse {
            x,
            y,
            button_mask,
            wheel_delta_y,
            wheel_delta_x,
        } => {
            input_state.last_abs_button_mask = button_mask;
            NativeMessage::MouseEvent {
                x,
                y,
                button_mask,
                wheel_delta_y,
                wheel_delta_x,
            }
        }
        NativeOutbound::MonitorMouse {
            monitor_index,
            x,
            y,
            button_mask,
            wheel_delta_y,
            wheel_delta_x,
        } => {
            if !caps.multi_monitor {
                return ConvertedOutbound::Skip;
            }
            input_state.last_mon_button_mask = Some((monitor_index, button_mask));
            NativeMessage::MonitorMouseEvent {
                monitor_index,
                x,
                y,
                button_mask,
                wheel_delta_y,
                wheel_delta_x,
            }
        }
        NativeOutbound::RelativeMouse {
            dx,
            dy,
            button_mask,
            wheel_delta_y,
            wheel_delta_x,
        } => {
            if !caps.relative_mouse {
                return ConvertedOutbound::Skip;
            }
            let clean_mask = button_mask & RELATIVE_MOUSE_BUTTON_MASK;
            input_state.last_rel_button_mask = clean_mask;
            NativeMessage::RelativeMouseEvent {
                dx: dx.clamp(-RELATIVE_MOUSE_DELTA_MAX, RELATIVE_MOUSE_DELTA_MAX),
                dy: dy.clamp(-RELATIVE_MOUSE_DELTA_MAX, RELATIVE_MOUSE_DELTA_MAX),
                button_mask: clean_mask,
                wheel_delta_y,
                wheel_delta_x,
            }
        }
        NativeOutbound::PenEvent(ev) => {
            if !caps.pen_input {
                return ConvertedOutbound::Skip;
            }
            NativeMessage::PenEvent(ev.sanitized())
        }
        NativeOutbound::PinchGesture(ev) => {
            if !caps.precision_gesture {
                return ConvertedOutbound::Skip;
            }
            NativeMessage::PinchGestureEvent(ev.sanitized())
        }
        NativeOutbound::AnnotationEvent(ev) => {
            if !caps.annotations {
                return ConvertedOutbound::Skip;
            }
            NativeMessage::AnnotationEvent(ev.sanitized())
        }
        NativeOutbound::SupportChatMessage(msg) => {
            if !caps.support_chat {
                return ConvertedOutbound::Skip;
            }
            let Ok(clean) = msg.validated() else {
                return ConvertedOutbound::Skip;
            };
            NativeMessage::SupportChatMessage(clean)
        }
        NativeOutbound::Key { keysym, pressed } => NativeMessage::KeyEvent { keysym, pressed },
        NativeOutbound::Clipboard(text) => NativeMessage::ClipboardSet(text),
        NativeOutbound::ClipboardImage(img) => {
            return if caps.clipboard_image {
                ConvertedOutbound::ClipboardImage(img)
            } else {
                ConvertedOutbound::Skip
            };
        }
        NativeOutbound::SelectMonitor(idx) => NativeMessage::SelectMonitor(idx),
        NativeOutbound::SubscribeMonitors(monitors) => {
            if !caps.multi_monitor {
                return ConvertedOutbound::Skip;
            }
            let payload = SubscribeMonitorsPayload::new(monitors);
            {
                let mut guard = subscribed_list
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                *guard = payload.monitors.clone();
            }
            subscribed_gen.fetch_add(1, Ordering::Release);
            NativeMessage::SubscribeMonitors(payload)
        }
        NativeOutbound::RequestKeyframe => NativeMessage::RequestKeyframe,
        NativeOutbound::FileUpload { filename, data } => {
            NativeMessage::FileUpload { filename, data }
        }
        NativeOutbound::SetAudio(enabled) => {
            if !caps.audio {
                return ConvertedOutbound::Skip;
            }
            NativeMessage::SetAudio(enabled)
        }
        NativeOutbound::UiTreeRequest(req) => {
            if !caps.ui_automation {
                return ConvertedOutbound::Skip;
            }
            NativeMessage::UiTreeRequest(req)
        }
        NativeOutbound::HostUpdateRequest(req) => {
            if !caps.remote_update {
                return ConvertedOutbound::Skip;
            }
            NativeMessage::HostUpdateRequest(req)
        }
        NativeOutbound::FileListRequest(req) => {
            if !caps.file_transfer_v2 {
                return ConvertedOutbound::Skip;
            }
            NativeMessage::FileListRequest(req)
        }
        NativeOutbound::FileTransferBegin(mut req) => {
            if !caps.file_transfer_v2 {
                return ConvertedOutbound::Skip;
            }
            if !caps.file_browser {
                if req.relative_path.is_some() || req.remote_dir.is_some() {
                    return ConvertedOutbound::Skip;
                }
                req.resume_key = None;
                req.resume_offset = None;
                req.resume_prefix_sha256 = None;
            }
            NativeMessage::FileTransferBegin(req)
        }
        NativeOutbound::FileTransferCancel(req) => {
            if !caps.file_transfer_v2 {
                return ConvertedOutbound::Skip;
            }
            NativeMessage::FileTransferCancel(req)
        }
        NativeOutbound::PowerActionRequest(req) => {
            if !caps.power_actions {
                return ConvertedOutbound::Skip;
            }
            NativeMessage::PowerActionRequest(req)
        }
        NativeOutbound::DisplayModeRequest(req) => {
            if !caps.display_resize {
                return ConvertedOutbound::Skip;
            }
            NativeMessage::DisplayModeRequest(req)
        }
        NativeOutbound::PrivacyCurtainRequest(req) => {
            if !caps.privacy_curtain {
                return ConvertedOutbound::Skip;
            }
            NativeMessage::PrivacyCurtainRequest(req)
        }
        NativeOutbound::VideoCodecConfig(mut cfg) => {
            if !caps.video_codec {
                return ConvertedOutbound::Skip;
            }
            if !caps.mobile_abr {
                cfg.min_bitrate_kbps = 0;
                cfg.max_fps = 0;
                cfg.keyframe_interval_secs = 0;
                cfg.low_bandwidth_profile = false;
            }
            let clean = cfg.sanitized();
            *last_video_cfg
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = clean;
            NativeMessage::VideoCodecConfig(clean)
        }
        NativeOutbound::WindowControlRequest(req) => {
            if !caps.window_control {
                return ConvertedOutbound::Skip;
            }
            NativeMessage::WindowControlRequest(req)
        }
        NativeOutbound::ShellControl(ctrl) => {
            if !caps.remote_shell_and_owner {
                return ConvertedOutbound::Skip;
            }
            NativeMessage::ShellControl(ctrl)
        }
        NativeOutbound::FileBrowserRequest(req) => {
            if !caps.file_browser {
                return ConvertedOutbound::Skip;
            }
            NativeMessage::FileBrowserRequest(req)
        }
        NativeOutbound::TouchEvent(ev) => {
            if !caps.touch_input {
                return ConvertedOutbound::Skip;
            }
            let Ok(clean) = ev.validated() else {
                return ConvertedOutbound::Skip;
            };
            NativeMessage::TouchEvent(clean)
        }
        NativeOutbound::GamepadEvent(ev) => {
            if !caps.gamepad_and_owner {
                return ConvertedOutbound::Skip;
            }
            let Ok(clean) = ev.validated() else {
                return ConvertedOutbound::Skip;
            };
            NativeMessage::GamepadEvent(clean)
        }
        NativeOutbound::Close => return ConvertedOutbound::Close,
    };
    ConvertedOutbound::Message(Box::new(msg))
}

/// Cancel-safe bounded QUIC lane enqueue that immediately yields on `writer_shutdown` or any
/// fatal lane writer error so a backpressured lane can never stall `Close` or teardown.
async fn send_quic_lane_or_abort<T>(
    tx: &mpsc::Sender<T>,
    item: T,
    writer_shutdown: &mut watch::Receiver<bool>,
    q_err_rx: &mut mpsc::Receiver<String>,
    fatal_err: &mut Option<String>,
) -> bool {
    if is_watch_true_or_closed(writer_shutdown) {
        return false;
    }
    tokio::select! {
        biased;
        _ = wait_watch_true_or_closed(writer_shutdown) => false,
        err_opt = q_err_rx.recv() => {
            if let Some(err) = err_opt {
                *fatal_err = Some(err);
            }
            false
        }
        permit = tx.reserve() => {
            match permit {
                Ok(p) => {
                    p.send(item);
                    true
                }
                Err(_) => false,
            }
        }
    }
}

async fn dial_tcp_tls_transport(
    host: &HostConfig,
    clean_host: &str,
    addr: &str,
    transport_timeout: Duration,
) -> Result<ClientNativeTransport, String> {
    let ssh_enabled = host.ssh_tunnel.as_ref().is_some_and(|s| s.enabled);
    let transport = connect_host_transport(host, transport_timeout)
        .await
        .map_err(|e| format!("Failed connecting to VersyxDesk Native host at {addr}: {e}"))?;

    let tls_cfg = build_client_tls_config();
    let connector = TlsConnector::from(tls_cfg);
    let server_name = if let Ok(ip) = clean_host.parse::<IpAddr>() {
        ServerName::IpAddress(ip.into())
    } else {
        ServerName::try_from(clean_host.to_string())
            .unwrap_or_else(|_| ServerName::try_from("versyxdesk.local".to_string()).unwrap())
    };

    let tls_stream = tokio::time::timeout(
        Duration::from_secs(10),
        connector.connect(server_name, transport),
    )
    .await
    .map_err(|_| format!("TLS handshake timed out with {addr}"))?
    .map_err(|e| format!("TLS handshake failed with {addr}: {e}"))?;

    let cert_sha256 = {
        let (_, tls_conn) = tls_stream.get_ref();
        let leaf = tls_conn
            .peer_certificates()
            .and_then(|certs| certs.first())
            .ok_or_else(|| "VersyxDesk Native host presented no TLS certificate".to_string())?;
        cert_sha256_bytes(leaf.as_ref())
    };

    Ok(ClientNativeTransport::TcpTls {
        tls_stream: Box::new(tls_stream),
        cert_sha256,
        kind: if ssh_enabled {
            ActiveTransportKind::SshTcp
        } else {
            ActiveTransportKind::Tcp
        },
    })
}

async fn dial_quic_transport(
    clean_host: &str,
    port: u16,
    timeout: Duration,
) -> Result<ClientNativeTransport, String> {
    let (endpoint, conn) = connect_quic_peer(clean_host, port, timeout).await?;
    let cert_sha256 = match extract_quic_peer_cert_sha256(&conn) {
        Ok(fp) => fp,
        Err(err) => {
            endpoint.close(
                QuicVarInt::from_u32(QUIC_ERR_GRACEFUL_CLOSE),
                b"missing cert",
            );
            return Err(err);
        }
    };
    Ok(ClientNativeTransport::Quic {
        endpoint,
        conn,
        cert_sha256,
    })
}

/// Establishes either QUIC (UDP + TLS 1.3) or TLS-over-TCP per `host.transport_mode`.
/// In `Auto` mode, races ONLY the transport + TLS 1.3 handshake (with a 150 ms QUIC head-start,
/// cancelling the delay immediately on fast QUIC failure) and immediately drops the losing
/// transport BEFORE sending `ClientAuth` so Knock-to-Connect and `AuthRateLimiter` never observe
/// duplicate attempts.
async fn connect_native_transport_with_mode(
    host: &HostConfig,
    clean_host: &str,
    addr: &str,
    port: u16,
    shutdown_rx: &mut watch::Receiver<bool>,
) -> Result<Option<ClientNativeTransport>, String> {
    let ssh_enabled = host.ssh_tunnel.as_ref().is_some_and(|s| s.enabled);
    let mode = host.transport_mode.unwrap_or(NativeTransportMode::Auto);
    let transport_timeout = if ssh_enabled {
        Duration::from_secs(15)
    } else {
        Duration::from_secs(10)
    };

    if ssh_enabled {
        if mode == NativeTransportMode::Quic {
            return Err(
                "QUIC (UDP) transport cannot be used over an SSH Jump Host tunnel (SSH forwards TCP only). Switch Transport to Auto or TCP."
                    .into(),
            );
        }
        return tokio::select! {
            biased;
            _ = wait_watch_true_or_closed(shutdown_rx) => Ok(None),
            res = dial_tcp_tls_transport(host, clean_host, addr, transport_timeout) => res.map(Some),
        };
    }

    match mode {
        NativeTransportMode::Tcp => tokio::select! {
            biased;
            _ = wait_watch_true_or_closed(shutdown_rx) => Ok(None),
            res = dial_tcp_tls_transport(host, clean_host, addr, transport_timeout) => res.map(Some),
        },
        NativeTransportMode::Quic => tokio::select! {
            biased;
            _ = wait_watch_true_or_closed(shutdown_rx) => Ok(None),
            res = dial_quic_transport(clean_host, port, transport_timeout) => res.map(Some),
        },
        NativeTransportMode::Auto => {
            let race_start = tokio::time::Instant::now();
            let quic_fut = dial_quic_transport(clean_host, port, transport_timeout);
            tokio::pin!(quic_fut);

            // Phase 1: Happy-Eyeballs QUIC head-start (cancelled immediately on QUIC success or fast failure).
            let mut quic_err: Option<String> = None;
            let stagger = tokio::time::sleep(QUIC_AUTO_STAGGER_DELAY);
            tokio::pin!(stagger);
            tokio::select! {
                biased;
                _ = wait_watch_true_or_closed(shutdown_rx) => {
                    return Ok(None);
                }
                res = &mut quic_fut => {
                    match res {
                        Ok(t) => return Ok(Some(t)),
                        Err(err) => quic_err = Some(err),
                    }
                }
                _ = &mut stagger => {}
            }

            // If QUIC already failed fast during the head-start, fall straight back to TCP+TLS.
            if let Some(q_err) = quic_err {
                return tokio::select! {
                    biased;
                    _ = wait_watch_true_or_closed(shutdown_rx) => Ok(None),
                    res = dial_tcp_tls_transport(host, clean_host, addr, transport_timeout) => {
                        res.map(Some)
                            .map_err(|tcp_err| format!("{tcp_err} (QUIC also failed: {q_err})"))
                    }
                };
            }

            // Phase 2: Race TCP+TLS alongside the still-in-flight QUIC attempt; first winner drops loser.
            // If TCP fails while QUIC is still silent (e.g. dead port where UDP Initials get no reply),
            // grant QUIC a bounded grace window (250 ms loopback / 850 ms LAN & WAN) so dead ports
            // fail promptly while UDP-only firewalls still complete 1-RTT handshakes.
            let min_grace_on_tcp_err = if is_loopback_target(clean_host) {
                QUIC_AUTO_MIN_GRACE_LOOPBACK_ON_TCP_ERR
            } else {
                QUIC_AUTO_MIN_GRACE_REMOTE_ON_TCP_ERR
            };
            let tcp_fut = dial_tcp_tls_transport(host, clean_host, addr, transport_timeout);
            tokio::pin!(tcp_fut);
            let mut quic_failed: Option<String> = None;
            let mut tcp_failed: Option<String> = None;
            let mut quic_grace_deadline: Option<tokio::time::Instant> = None;
            loop {
                let grace_sleep = async {
                    if let Some(dl) = quic_grace_deadline {
                        tokio::time::sleep_until(dl).await;
                    } else {
                        std::future::pending::<()>().await;
                    }
                };
                tokio::select! {
                    biased;
                    _ = wait_watch_true_or_closed(shutdown_rx) => {
                        return Ok(None);
                    }
                    res = &mut quic_fut, if quic_failed.is_none() => {
                        match res {
                            Ok(t) => return Ok(Some(t)),
                            Err(err) => {
                                quic_failed = Some(err);
                                if let Some(t_err) = tcp_failed {
                                    return Err(format!(
                                        "{t_err} (QUIC also failed: {})",
                                        quic_failed.unwrap_or_default()
                                    ));
                                }
                            }
                        }
                    }
                    res = &mut tcp_fut, if tcp_failed.is_none() => {
                        match res {
                            Ok(t) => return Ok(Some(t)),
                            Err(err) => {
                                tcp_failed = Some(err);
                                if let Some(q_err) = quic_failed {
                                    return Err(format!(
                                        "{} (QUIC also failed: {q_err})",
                                        tcp_failed.unwrap_or_default()
                                    ));
                                }
                                let min_dl = race_start + min_grace_on_tcp_err;
                                if tokio::time::Instant::now() >= min_dl {
                                    return Err(format!(
                                        "{} (QUIC handshake timed out)",
                                        tcp_failed.unwrap_or_default()
                                    ));
                                }
                                quic_grace_deadline = Some(min_dl);
                            }
                        }
                    }
                    _ = grace_sleep, if quic_grace_deadline.is_some() => {
                        return Err(format!(
                            "{} (QUIC handshake timed out)",
                            tcp_failed.unwrap_or_default()
                        ));
                    }
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_direct_native_loop(
    host: HostConfig,
    initial_audio_enabled: bool,
    audio_sink: Option<AudioSinkSlot>,
    cursor_sink: Option<CursorSinkSlot>,
    recording_tap: Option<RecordingTapSlot>,
    shell_sink: Option<ShellSinkSlot>,
    options: NativeClientOptions,
    ev_tx: mpsc::Sender<DirectNativeEvent>,
    mut out_rx: mpsc::UnboundedReceiver<NativeOutbound>,
    mut input_rx: mpsc::UnboundedReceiver<NativeOutbound>,
    mut shell_in_rx: mpsc::Receiver<ShellIoPayload>,
    mut bulk_rx: mpsc::Receiver<FileChunkPayload>,
    mut shutdown_rx: watch::Receiver<bool>,
    network_changed_rx: watch::Receiver<u64>,
    ui_automation_supported_flag: Arc<AtomicBool>,
    remote_update_supported_flag: Arc<AtomicBool>,
    file_transfer_v2_supported_flag: Arc<AtomicBool>,
    max_chunked_file_bytes_slot: Arc<AtomicU64>,
    power_actions_supported_flag: Arc<AtomicBool>,
    display_resize_supported_flag: Arc<AtomicBool>,
    privacy_curtain_supported_flag: Arc<AtomicBool>,
    video_codec_supported_flag: Arc<AtomicBool>,
    window_control_supported_flag: Arc<AtomicBool>,
    relative_mouse_supported_flag: Arc<AtomicBool>,
    pen_input_supported_flag: Arc<AtomicBool>,
    precision_gesture_supported_flag: Arc<AtomicBool>,
    annotations_supported_flag: Arc<AtomicBool>,
    support_chat_supported_flag: Arc<AtomicBool>,
    remote_shell_supported_flag: Arc<AtomicBool>,
    file_browser_supported_flag: Arc<AtomicBool>,
    touch_input_supported_flag: Arc<AtomicBool>,
    gamepad_supported_flag: Arc<AtomicBool>,
    mobile_abr_supported_flag: Arc<AtomicBool>,
    internal_out_tx: mpsc::UnboundedSender<NativeOutbound>,
    pending_ui_reqs: PendingUiReqMap,
    pending_window_control_reqs: PendingWindowControlReqMap,
    pending_file_list_reqs: PendingFileListReqMap,
    pending_file_browser_reqs: PendingFileBrowserReqMap,
    pending_power_reqs: PendingPowerReqMap,
    pending_display_reqs: PendingDisplayReqMap,
    active_transfer_sinks: TransferSinkMap,
) -> Result<(), String> {
    let port = if host.port == 0 {
        NATIVE_DEFAULT_PORT
    } else {
        host.port
    };
    let clean_host = host
        .hostname
        .trim()
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(host.hostname.trim());
    let addr = match clean_host.parse::<IpAddr>() {
        Ok(ip) => std::net::SocketAddr::new(ip, port).to_string(),
        Err(_) => format!("{clean_host}:{port}"),
    };

    let Some(established) =
        connect_native_transport_with_mode(&host, clean_host, &addr, port, &mut shutdown_rx).await?
    else {
        return Ok(());
    };

    let (
        active_transport_kind,
        server_cert_sha256,
        mut quic_ep_guard,
        quic_rebind_target,
        quic_conn,
        mut reader,
        mut writer,
    ) =
        match established {
            ClientNativeTransport::TcpTls {
                tls_stream,
                cert_sha256,
                kind,
            } => {
                // Enforce pre-auth TLS certificate pinning BEFORE sending ClientAuth.
                if let Some(ref pinned) = host.pinned_cert_sha256
                    && !pinned.trim().is_empty()
                {
                    crate::desktop::discovery::verify_pinned_cert_sha256(pinned, &cert_sha256)?;
                }
                let (raw_reader, raw_writer) = tokio::io::split(*tls_stream);
                (
                    kind,
                    cert_sha256,
                    QuicEndpointDropGuard::new(None),
                    None,
                    None,
                    ClientControlRead::Tcp(BufReader::with_capacity(64 * 1024, raw_reader)),
                    ClientControlWrite::Tcp(raw_writer),
                )
            }
            ClientNativeTransport::Quic {
                endpoint,
                conn,
                cert_sha256,
            } => {
                let rebind_target = Some((endpoint.clone(), conn.remote_address().ip()));
                let ep_guard = QuicEndpointDropGuard::new(Some(endpoint));
                // Enforce pre-auth TLS certificate pinning BEFORE opening any QUIC stream or sending ClientAuth.
                if let Some(ref pinned) = host.pinned_cert_sha256
                    && !pinned.trim().is_empty()
                {
                    crate::desktop::discovery::verify_pinned_cert_sha256(pinned, &cert_sha256)?;
                }
                let (mut ctrl_send, ctrl_recv) = tokio::time::timeout(
                    Duration::from_secs(10),
                    conn.open_bi(),
                )
                .await
                .map_err(|_| format!("Timed out opening QUIC control stream with {addr}"))?
                .map_err(|e| format!("Failed opening QUIC control stream with {addr}: {e}"))?;
                write_lane_header(&mut ctrl_send, QuicLaneId::Control).await?;
                (
                    ActiveTransportKind::Quic,
                    cert_sha256,
                    ep_guard,
                    rebind_target,
                    Some(conn),
                    ClientControlRead::Quic(BufReader::with_capacity(64 * 1024, ctrl_recv)),
                    ClientControlWrite::Quic(ctrl_send),
                )
            }
        };

    // 1. Read ServerHello (strict pre-auth packet size cap)
    let hello = match tokio::time::timeout(
        Duration::from_secs(10),
        reader.read_msg_with_limit(MAX_PREAUTH_PACKET_BYTES * 8),
    )
    .await
    .map_err(|_| "Timed out waiting for VersyxDesk Native ServerHello".to_string())??
    {
        NativeMessage::ServerHello(h) => h,
        other => {
            return Err(format!(
                "Expected ServerHello from VersyxDesk Native host, got {other:?}"
            ));
        }
    };

    if hello.version != NATIVE_PROTOCOL_VERSION {
        return Err(format!(
            "Incompatible VersyxDesk Native protocol version {} (expected {}). Update VersyxDesk and VersyxDesk-Host to matching versions.",
            hello.version, NATIVE_PROTOCOL_VERSION
        ));
    }

    // 2. Send Channel-Bound Mutual HMAC-SHA256 Auth (bound to TLS leaf cert + both nonces)
    let secret = host.password.as_deref().unwrap_or("");
    if secret.trim().is_empty() {
        return Err(
            "Access token / password is required for VersyxDesk Native connections.".into(),
        );
    }
    let mut client_nonce = [0u8; 32];
    rand::rng().fill_bytes(&mut client_nonce);
    let proof = compute_client_auth_hmac(secret, &server_cert_sha256, &hello.nonce, &client_nonce);
    let client_name = sanitize_client_name_override(options.client_name.as_deref());
    let (client_h264_capable, client_hevc_capable, client_mm_video_capable) =
        if let Some(ref ext) = options.external_video {
            (
                ext.h264_capable,
                ext.hevc_capable,
                ext.multi_monitor_video_capable && (ext.h264_capable || ext.hevc_capable),
            )
        } else {
            // Lazily probe Windows Media Foundation decoder MFTs off the async executor (cached per process).
            let caps = tokio::task::spawn_blocking(|| probe_client_video_capabilities().clone())
                .await
                .unwrap_or_default();
            (
                caps.h264_decoder,
                caps.hevc_decoder,
                caps.h264_decoder || caps.hevc_decoder,
            )
        };
    writer
        .write_msg(&NativeMessage::ClientAuth(ClientAuthPayload {
            hmac_sha256: proof,
            client_nonce,
            client_name,
            preferred_quality: 82,
            audio_capable: true,
            enable_audio: initial_audio_enabled,
            clipboard_image_capable: true,
            telemetry_capable: true,
            ui_automation_capable: true,
            remote_update_capable: true,
            cursor_shape_capable: true,
            multi_monitor_capable: true,
            file_transfer_v2_capable: true,
            power_actions_capable: true,
            display_mode_capable: true,
            privacy_curtain_capable: true,
            auth_pending_capable: true,
            video_h264_capable: client_h264_capable,
            video_hevc_capable: client_hevc_capable,
            multi_monitor_video_capable: client_mm_video_capable,
            relative_mouse_capable: true,
            pen_input_capable: true,
            precision_gesture_capable: true,
            attended_support_capable: true,
            remote_shell_capable: true,
            file_browser_capable: true,
            touch_input_capable: options.touch_input_capable,
            gamepad_capable: options.gamepad_capable,
            mobile_abr_capable: options.mobile_abr_capable,
        }))
        .await?;

    // 3. Read optional single `0x41 AuthPending` (Attended Knock-to-Connect) then `0x03 AuthResult`
    //    & verify mutual server proof (post-auth host metadata lives strictly in AuthResult).
    let mut saw_auth_pending = false;
    let mut auth_read_timeout = Duration::from_secs(10);
    let auth = loop {
        let next_msg = tokio::select! {
            biased;
            _ = wait_watch_true_or_closed(&mut shutdown_rx) => {
                writer.shutdown_graceful().await;
                return Ok(());
            }
            res = tokio::time::timeout(
                auth_read_timeout,
                reader.read_msg_with_limit(MAX_PREAUTH_PACKET_BYTES * 8),
            ) => {
                res.map_err(|_| {
                    if saw_auth_pending {
                        "Connection approval timed out on remote host.".to_string()
                    } else {
                        "Timed out waiting for authentication response".to_string()
                    }
                })??
            }
        };
        match next_msg {
            NativeMessage::AuthPending(pending) if !saw_auth_pending => {
                saw_auth_pending = true;
                let clean = pending.sanitized();
                auth_read_timeout = Duration::from_secs(u64::from(clean.timeout_secs) + 10);
                let _ = ev_tx
                    .send(DirectNativeEvent::ApprovalPending {
                        timeout_secs: clean.timeout_secs,
                    })
                    .await;
            }
            NativeMessage::AuthPending(_) => {
                return Err("Host sent unexpected duplicate AuthPending packet.".into());
            }
            NativeMessage::AuthResult(r) => break r,
            other => return Err(format!("Expected AuthResult, got {other:?}")),
        }
    };
    if !auth.ok {
        let msg = auth.message.trim();
        return Err(if msg.is_empty() {
            "Authentication rejected by VersyxDesk Native host (check access token/password)."
                .into()
        } else if crate::desktop::reconnect::is_non_recoverable_disconnect_error(msg) {
            msg.to_string()
        } else {
            format!("Authentication rejected by host: {msg}")
        });
    }
    if !verify_server_auth_hmac(
        secret,
        &server_cert_sha256,
        &hello.nonce,
        &client_nonce,
        &auth.server_hmac,
    ) {
        return Err(
            "VersyxDesk Native host failed mutual TLS certificate authentication (possible MITM or mismatched host)."
                .into(),
        );
    }

    let init_host_version = normalize_host_version(&auth.host_version);
    let host_audio_supported = auth.audio_supported;
    let host_audio_allowed = auth.audio_supported && auth.audio_allowed;
    let host_clipboard_image_supported = auth.clipboard_image_supported;
    let host_telemetry_supported = auth.telemetry_supported;
    let host_ui_automation_supported = auth.ui_automation_supported;
    let host_ui_automation_allowed = auth.ui_automation_supported && auth.ui_automation_allowed;
    let host_remote_update_supported = auth.remote_update_supported;
    let host_remote_update_allowed = auth.remote_update_supported && auth.remote_update_allowed;
    let host_install_mode = normalize_host_install_mode(auth.host_install_mode.as_deref());
    let host_cursor_shape_supported = auth.cursor_shape_supported;
    let host_multi_monitor_supported = auth.multi_monitor_supported;
    let host_file_transfer_v2_supported = auth.file_transfer_v2_supported;
    let host_max_chunked_file_bytes = if host_file_transfer_v2_supported {
        if auth.max_chunked_file_bytes == 0 {
            MAX_CHUNKED_FILE_BYTES
        } else {
            auth.max_chunked_file_bytes.min(MAX_CHUNKED_FILE_BYTES)
        }
    } else {
        0
    };
    let host_power_actions_supported = auth.power_actions_supported;
    let host_power_actions_allowed = auth.power_actions_supported && auth.power_actions_allowed;
    let host_mac_address = auth
        .host_mac_address
        .as_deref()
        .and_then(|raw| parse_and_normalize_mac(raw).ok().map(|(_, canon)| canon));
    let host_display_resize_supported = auth.display_resize_supported;
    let host_display_resize_allowed = auth.display_resize_supported && auth.display_resize_allowed;
    let host_headless_display = auth.headless_display.map(HeadlessDisplayStatus::sanitized);
    let host_privacy_curtain_supported = auth.privacy_curtain_supported;
    let host_privacy_curtain_allowed =
        auth.privacy_curtain_supported && auth.privacy_curtain_allowed;
    let host_privacy_curtain_active =
        auth.privacy_curtain_supported && auth.privacy_curtain_active;
    let host_privacy_curtain_local_input_locked =
        host_privacy_curtain_active && auth.privacy_curtain_local_input_locked;
    let host_video_h264_supported = auth.video_h264_supported && client_h264_capable;
    let host_video_hevc_supported = auth.video_hevc_supported && client_hevc_capable;
    let host_video_codec_supported = host_video_h264_supported || host_video_hevc_supported;
    let host_multi_monitor_video_supported = auth.multi_monitor_video_supported
        && host_multi_monitor_supported
        && host_video_codec_supported
        && client_mm_video_capable;
    let host_video_encoder_name = auth.video_encoder_name.as_deref().and_then(|s| {
        let cleaned: String = s
            .chars()
            .filter(|c| !c.is_control())
            .collect::<String>()
            .trim()
            .chars()
            .take(80)
            .collect();
        if cleaned.is_empty() {
            None
        } else {
            Some(cleaned)
        }
    });
    let host_token_label = auth.token_label.as_deref().and_then(|s| {
        let cleaned: String = s
            .chars()
            .filter(|c| {
                !c.is_control()
                    && !matches!(
                        c,
                        '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
                    )
            })
            .collect::<String>()
            .trim()
            .chars()
            .take(48)
            .collect();
        if cleaned.is_empty() {
            None
        } else {
            Some(cleaned)
        }
    });
    let host_token_role = auth.token_role;
    let host_token_expires_at = auth.token_expires_at.as_deref().and_then(|s| {
        let trimmed = s.trim();
        chrono::DateTime::parse_from_rfc3339(trimmed)
            .ok()
            .map(|dt| {
                dt.with_timezone(&chrono::Utc)
                    .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
            })
    });
    let host_input_allowed = auth.input_allowed.unwrap_or(true);
    let host_clipboard_allowed = auth.clipboard_allowed.unwrap_or(true);
    let host_files_allowed = auth.files_allowed.unwrap_or(true);
    let host_window_control_supported = auth.window_control_supported;
    let host_relative_mouse_supported = auth.relative_mouse_supported;
    let host_pen_input_supported = auth.pen_input_supported;
    let host_precision_gesture_supported = auth.precision_gesture_supported;
    let host_annotations_supported = auth.annotations_supported;
    let host_annotations_allowed = auth.annotations_supported && auth.annotations_allowed;
    let host_support_chat_supported = auth.support_chat_supported;
    let host_support_chat_allowed = auth.support_chat_supported && auth.support_chat_allowed;
    let host_is_owner_token = !matches!(auth.token_role, Some(role) if role != TokenRole::Owner);
    let host_remote_shell_supported = auth.remote_shell_supported;
    let host_remote_shell_allowed =
        auth.remote_shell_supported && auth.remote_shell_allowed && host_is_owner_token;
    let host_file_browser_supported = auth.file_browser_supported;
    let host_file_browser_allowed =
        auth.file_browser_supported && auth.file_browser_allowed && host_is_owner_token;
    let host_touch_input_supported = auth.touch_input_supported && options.touch_input_capable;
    let host_gamepad_supported =
        auth.gamepad_supported && options.gamepad_capable && host_is_owner_token;
    let host_gamepad_allowed = host_gamepad_supported && auth.gamepad_allowed;
    let host_gamepad_driver_available = host_gamepad_supported && auth.gamepad_driver_available;
    let host_mobile_abr_supported = auth.mobile_abr_supported && options.mobile_abr_capable;
    ui_automation_supported_flag.store(host_ui_automation_supported, Ordering::Release);
    remote_update_supported_flag.store(host_remote_update_supported, Ordering::Release);
    file_transfer_v2_supported_flag.store(host_file_transfer_v2_supported, Ordering::Release);
    max_chunked_file_bytes_slot.store(host_max_chunked_file_bytes, Ordering::Release);
    power_actions_supported_flag.store(host_power_actions_supported, Ordering::Release);
    display_resize_supported_flag.store(host_display_resize_supported, Ordering::Release);
    privacy_curtain_supported_flag.store(host_privacy_curtain_supported, Ordering::Release);
    video_codec_supported_flag.store(host_video_codec_supported, Ordering::Release);
    window_control_supported_flag.store(host_window_control_supported, Ordering::Release);
    relative_mouse_supported_flag.store(host_relative_mouse_supported, Ordering::Release);
    pen_input_supported_flag.store(host_pen_input_supported, Ordering::Release);
    precision_gesture_supported_flag.store(host_precision_gesture_supported, Ordering::Release);
    annotations_supported_flag.store(host_annotations_supported, Ordering::Release);
    support_chat_supported_flag.store(host_support_chat_supported, Ordering::Release);
    remote_shell_supported_flag.store(host_remote_shell_supported, Ordering::Release);
    file_browser_supported_flag.store(host_file_browser_supported, Ordering::Release);
    touch_input_supported_flag.store(host_touch_input_supported, Ordering::Release);
    gamepad_supported_flag.store(host_gamepad_supported, Ordering::Release);
    mobile_abr_supported_flag.store(host_mobile_abr_supported, Ordering::Release);

    // Prefer post-auth metadata from AuthResult (falls back to ServerHello for mock servers).
    let (init_w, init_h, init_name, init_monitors, init_active_mon) =
        if auth.width > 0 && auth.height > 0 {
            (
                auth.width,
                auth.height,
                if auth.host_name.is_empty() {
                    hello.host_name.clone()
                } else {
                    auth.host_name.clone()
                },
                auth.monitors.clone(),
                auth.active_monitor,
            )
        } else {
            (
                hello.width,
                hello.height,
                hello.host_name.clone(),
                hello.monitors.clone(),
                hello.active_monitor,
            )
        };

    if init_w == 0
        || init_h == 0
        || init_w > MAX_NATIVE_FB_WIDTH
        || init_h > MAX_NATIVE_FB_HEIGHT
    {
        return Err(format!(
            "VersyxDesk Native host reported invalid display dimensions {init_w}x{init_h}"
        ));
    }
    let mut cur_w = init_w;
    let mut cur_h = init_h;
    let fb_bytes = (cur_w as usize)
        .checked_mul(cur_h as usize)
        .and_then(|p| p.checked_mul(4))
        .ok_or_else(|| "Native display dimensions overflow".to_string())?;
    let mut rgba_buf = if options.external_video.is_some() {
        Arc::new(Vec::new())
    } else {
        Arc::new(vec![0u8; fb_bytes])
    };
    let mut spare_video_buf: Option<Arc<Vec<u8>>> = None;
    let mut frame_seq: u64 = 0;

    let _ = ev_tx
        .send(DirectNativeEvent::Ready {
            width: cur_w,
            height: cur_h,
            name: init_name,
            host_version: init_host_version,
            monitors: init_monitors,
            active_monitor: init_active_mon,
            audio_supported: host_audio_supported,
            audio_allowed: host_audio_allowed,
            clipboard_image_supported: host_clipboard_image_supported,
            telemetry_supported: host_telemetry_supported,
            ui_automation_supported: host_ui_automation_supported,
            ui_automation_allowed: host_ui_automation_allowed,
            remote_update_supported: host_remote_update_supported,
            remote_update_allowed: host_remote_update_allowed,
            host_install_mode,
            cursor_shape_supported: host_cursor_shape_supported,
            multi_monitor_supported: host_multi_monitor_supported,
            file_transfer_v2_supported: host_file_transfer_v2_supported,
            max_chunked_file_bytes: host_max_chunked_file_bytes,
            power_actions_supported: host_power_actions_supported,
            power_actions_allowed: host_power_actions_allowed,
            host_mac_address,
            display_resize_supported: host_display_resize_supported,
            display_resize_allowed: host_display_resize_allowed,
            headless_display: host_headless_display,
            privacy_curtain_supported: host_privacy_curtain_supported,
            privacy_curtain_allowed: host_privacy_curtain_allowed,
            privacy_curtain_active: host_privacy_curtain_active,
            privacy_curtain_local_input_locked: host_privacy_curtain_local_input_locked,
            video_h264_supported: host_video_h264_supported,
            video_hevc_supported: host_video_hevc_supported,
            video_encoder_name: host_video_encoder_name,
            token_label: host_token_label,
            token_role: host_token_role,
            token_expires_at: host_token_expires_at,
            input_allowed: host_input_allowed,
            clipboard_allowed: host_clipboard_allowed,
            files_allowed: host_files_allowed,
            window_control_supported: host_window_control_supported,
            relative_mouse_supported: host_relative_mouse_supported,
            pen_input_supported: host_pen_input_supported,
            precision_gesture_supported: host_precision_gesture_supported,
            annotations_supported: host_annotations_supported,
            annotations_allowed: host_annotations_allowed,
            support_chat_supported: host_support_chat_supported,
            support_chat_allowed: host_support_chat_allowed,
            remote_shell_supported: host_remote_shell_supported,
            remote_shell_allowed: host_remote_shell_allowed,
            file_browser_supported: host_file_browser_supported,
            file_browser_allowed: host_file_browser_allowed,
            touch_input_supported: host_touch_input_supported,
            gamepad_supported: host_gamepad_supported,
            gamepad_allowed: host_gamepad_allowed,
            gamepad_driver_available: host_gamepad_driver_available,
            mobile_abr_supported: host_mobile_abr_supported,
            active_transport: active_transport_kind,
        })
        .await;

    let initial_video_cfg_sanitized = options.initial_video_config.map(|mut c| {
        if !host_mobile_abr_supported {
            c.min_bitrate_kbps = 0;
            c.max_fps = 0;
            c.keyframe_interval_secs = 0;
            c.low_bandwidth_profile = false;
        }
        c.sanitized()
    });
    if host_video_codec_supported
        && let Some(init_cfg) = initial_video_cfg_sanitized
    {
        let _ = internal_out_tx.send(NativeOutbound::VideoCodecConfig(init_cfg));
    }

    let conn_epoch = Instant::now();
    let last_ping_us = Arc::new(AtomicU64::new(0));
    let active_primary_mon = Arc::new(AtomicU32::new(init_active_mon));
    let subscribed_monitors_list: Arc<Mutex<Vec<u32>>> = Arc::new(Mutex::new(Vec::new()));
    let subscribed_monitors_gen = Arc::new(AtomicU64::new(0));
    let last_configured_video_cfg: Arc<Mutex<VideoCodecConfigPayload>> = Arc::new(Mutex::new(
        initial_video_cfg_sanitized.unwrap_or_default(),
    ));

    // When running over QUIC, eagerly open the `Bulk` bidi lane (`0x06`, priority -10) right after
    // auth if the host supports v2 chunked transfers so downloads & uploads never wait on lazy
    // stream setup; otherwise `Bulk` opens lazily on the first legacy `FileUpload` (`0x25`).
    // Oneshot handoffs pass the Bulk and lazily-opened Shell bidi recv halves to the inbound tasks.
    let (quic_bulk_recv_tx, quic_bulk_recv_rx) = oneshot::channel::<QuicRecvStream>();
    let (quic_bulk_send_init, quic_bulk_recv_tx_lazy) = match (
        &quic_conn,
        host_file_transfer_v2_supported,
    ) {
        (Some(conn), true) => {
            let (mut b_send, b_recv) = tokio::time::timeout(Duration::from_secs(5), conn.open_bi())
                .await
                .map_err(|_| "Timed out opening QUIC Bulk stream".to_string())?
                .map_err(|e| format!("Failed opening QUIC Bulk stream: {e}"))?;
            write_lane_header(&mut b_send, QuicLaneId::Bulk).await?;
            let _ = quic_bulk_recv_tx.send(b_recv);
            (Some(b_send), None)
        }
        (Some(_), false) => (None, Some(quic_bulk_recv_tx)),
        (None, _) => (None, None),
    };
    let (quic_shell_recv_tx, quic_shell_recv_rx) = oneshot::channel::<QuicRecvStream>();
    let quic_extra_rx_bytes = Arc::new(AtomicU64::new(0));
    let quic_extra_audio_bytes = Arc::new(AtomicU64::new(0));

    let outbound_caps = OutboundCapabilityMask {
        audio: host_audio_supported,
        clipboard_image: host_clipboard_image_supported,
        ui_automation: host_ui_automation_supported,
        remote_update: host_remote_update_supported,
        multi_monitor: host_multi_monitor_supported,
        file_transfer_v2: host_file_transfer_v2_supported,
        power_actions: host_power_actions_supported,
        display_resize: host_display_resize_supported,
        privacy_curtain: host_privacy_curtain_supported,
        video_codec: host_video_codec_supported,
        window_control: host_window_control_supported,
        relative_mouse: host_relative_mouse_supported,
        pen_input: host_pen_input_supported,
        precision_gesture: host_precision_gesture_supported,
        annotations: host_annotations_supported,
        support_chat: host_support_chat_supported,
        remote_shell_and_owner: host_remote_shell_supported && host_is_owner_token,
        file_browser: host_file_browser_supported,
        touch_input: host_touch_input_supported,
        gamepad_and_owner: host_gamepad_supported && host_is_owner_token,
        mobile_abr: host_mobile_abr_supported,
    };

    // Dedicated writer task (never shares select! with read_native_message so large multi-chunk
    // frames can NEVER be cancelled mid-packet by keepalives or mouse input!).
    // Over QUIC, dispatches onto 4 independent prioritized lanes (Control +30, Input +25,
    // Shell 0, Bulk -10) so 2 GiB uploads or clipboard images never delay mouse/keyboard input.
    let mut writer_shutdown = shutdown_rx.clone();
    let mut writer_net_rx = network_changed_rx.clone();
    let _ = writer_net_rx.borrow_and_update();
    let writer_last_ping_us = last_ping_us.clone();
    let writer_subscribed_list = subscribed_monitors_list.clone();
    let writer_subscribed_gen = subscribed_monitors_gen.clone();
    let writer_video_cfg = last_configured_video_cfg.clone();
    let writer_quic_conn = quic_conn.clone();
    let writer_task = tokio::spawn(async move {
        // Send an initial ping quickly (~250ms) so live RTT populates immediately, then every 2s.
        let first_tick = tokio::time::Instant::now() + Duration::from_millis(250);
        let mut keepalive = tokio::time::interval_at(first_tick, Duration::from_secs(2));
        keepalive.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

        let mut shell_in_closed = false;
        let mut bulk_closed = false;
        let mut input_closed = false;
        let mut net_watch_closed = false;
        let mut input_state = CoalesceInputState::default();

        match writer {
            ClientControlWrite::Tcp(mut tcp_writer) => {
                loop {
                    tokio::select! {
                        biased;
                        _ = wait_watch_true_or_closed(&mut writer_shutdown) => {
                            break;
                        }
                        res = writer_net_rx.changed(), if !net_watch_closed => {
                            if res.is_err() {
                                net_watch_closed = true;
                                continue;
                            }
                            let _ = *writer_net_rx.borrow_and_update();
                            let sent_us = (conn_epoch.elapsed().as_micros() as u64).max(1);
                            writer_last_ping_us.store(sent_us, Ordering::Release);
                            write_native_message(&mut tcp_writer, &NativeMessage::Ping(sent_us)).await?;
                        }
                        _ = keepalive.tick() => {
                            let sent_us = (conn_epoch.elapsed().as_micros() as u64).max(1);
                            writer_last_ping_us.store(sent_us, Ordering::Release);
                            write_native_message(&mut tcp_writer, &NativeMessage::Ping(sent_us)).await?;
                        }
                        maybe_in = input_rx.recv(), if !input_closed => {
                            let Some(cmd) = maybe_in else {
                                input_closed = true;
                                continue;
                            };
                            let mut pending =
                                coalesce_native_outbound(cmd, &mut input_rx, input_state);
                            for slot in &mut pending {
                                let Some(item) = slot.take() else { continue };
                                match convert_outbound_to_wire(
                                    item,
                                    outbound_caps,
                                    &mut input_state,
                                    &writer_subscribed_list,
                                    &writer_subscribed_gen,
                                    &writer_video_cfg,
                                ) {
                                    ConvertedOutbound::Message(wire_msg) => {
                                        write_native_message(&mut tcp_writer, &wire_msg).await?;
                                    }
                                    ConvertedOutbound::ClipboardImage(img) => {
                                        write_clipboard_image_set(&mut tcp_writer, &img).await?;
                                    }
                                    ConvertedOutbound::Skip => continue,
                                    ConvertedOutbound::Close => {
                                        let _ = tokio::time::timeout(
                                            Duration::from_millis(250),
                                            tcp_writer.shutdown(),
                                        )
                                        .await;
                                        return Ok::<(), String>(());
                                    }
                                }
                            }
                        }
                        maybe_out = out_rx.recv() => {
                            let Some(cmd) = maybe_out else {
                                break;
                            };
                            let mut pending =
                                coalesce_native_outbound(cmd, &mut out_rx, input_state);
                            for slot in &mut pending {
                                let Some(item) = slot.take() else { continue };
                                match convert_outbound_to_wire(
                                    item,
                                    outbound_caps,
                                    &mut input_state,
                                    &writer_subscribed_list,
                                    &writer_subscribed_gen,
                                    &writer_video_cfg,
                                ) {
                                    ConvertedOutbound::Message(wire_msg) => {
                                        write_native_message(&mut tcp_writer, &wire_msg).await?;
                                    }
                                    ConvertedOutbound::ClipboardImage(img) => {
                                        write_clipboard_image_set(&mut tcp_writer, &img).await?;
                                    }
                                    ConvertedOutbound::Skip => continue,
                                    ConvertedOutbound::Close => {
                                        let _ = tokio::time::timeout(
                                            Duration::from_millis(250),
                                            tcp_writer.shutdown(),
                                        )
                                        .await;
                                        return Ok::<(), String>(());
                                    }
                                }
                            }
                        }
                        maybe_shell = shell_in_rx.recv(), if !shell_in_closed => {
                            match maybe_shell {
                                Some(io) => {
                                    if outbound_caps.remote_shell_and_owner {
                                        write_native_message(&mut tcp_writer, &NativeMessage::ShellInput(io))
                                            .await?;
                                    }
                                }
                                None => {
                                    shell_in_closed = true;
                                }
                            }
                        }
                        maybe_chunk = bulk_rx.recv(), if !bulk_closed => {
                            match maybe_chunk {
                                Some(chunk) => {
                                    if outbound_caps.file_transfer_v2 {
                                        write_native_message(
                                            &mut tcp_writer,
                                            &NativeMessage::FileChunkUpload(chunk),
                                        )
                                        .await?;
                                    }
                                }
                                None => {
                                    bulk_closed = true;
                                }
                            }
                        }
                    }
                }
                // Send TLS close_notify so the host sees a clean EOF instead of unexpected-eof.
                let _ = tokio::time::timeout(Duration::from_millis(250), tcp_writer.shutdown()).await;
                Ok::<(), String>(())
            }
            ClientControlWrite::Quic(mut ctrl_send) => {
                let conn = writer_quic_conn.expect("quic_conn present for Quic writer");
                let (q_ctrl_tx, mut q_ctrl_rx) = mpsc::channel::<QuicClientCtrlItem>(64);
                let (q_shell_ctrl_tx, mut q_shell_ctrl_rx) = mpsc::channel::<Box<NativeMessage>>(32);
                let (q_bulk_tx, mut q_bulk_rx) = mpsc::channel::<Box<NativeMessage>>(8);
                let (q_err_tx, mut q_err_rx) = mpsc::channel::<String>(4);
                let (sub_stop_tx, sub_stop_rx) = watch::channel(false);
                let mut lane_writers = ClientAbortOnDrop::new();

                // Control lane writer (+30): keepalive Pings + RFC 9000 socket migration + Control + ClipboardImage
                {
                    let c_conn = conn.clone();
                    let c_err = q_err_tx.clone();
                    let c_ping_us = writer_last_ping_us.clone();
                    let mut c_net_rx = writer_net_rx.clone();
                    let c_rebind = quic_rebind_target.clone();
                    let mut stop_rx = sub_stop_rx.clone();
                    let mut c_net_closed = false;
                    lane_writers.push(tokio::spawn(async move {
                        loop {
                            tokio::select! {
                                biased;
                                _ = wait_watch_true_or_closed(&mut stop_rx) => {
                                    break;
                                }
                                res = c_net_rx.changed(), if !c_net_closed => {
                                    if res.is_err() {
                                        c_net_closed = true;
                                        continue;
                                    }
                                    let _ = *c_net_rx.borrow_and_update();
                                    if let Some((ref ep, peer_ip)) = c_rebind {
                                        if let Err(err) = rebind_quic_client_endpoint(ep, peer_ip) {
                                            tracing::debug!("QUIC socket rebind skipped: {err}");
                                        } else {
                                            tracing::info!(
                                                "Rebound QUIC client UDP socket after network change for {peer_ip}"
                                            );
                                        }
                                    }
                                    let sent_us = (conn_epoch.elapsed().as_micros() as u64).max(1);
                                    c_ping_us.store(sent_us, Ordering::Release);
                                    if let Err(err) = write_native_message(
                                        &mut ctrl_send,
                                        &NativeMessage::Ping(sent_us),
                                    )
                                    .await
                                    {
                                        if !is_graceful_quic_close(&c_conn) {
                                            let _ = c_err.send(err).await;
                                        }
                                        break;
                                    }
                                }
                                _ = keepalive.tick() => {
                                    let sent_us = (conn_epoch.elapsed().as_micros() as u64).max(1);
                                    c_ping_us.store(sent_us, Ordering::Release);
                                    if let Err(err) = write_native_message(
                                        &mut ctrl_send,
                                        &NativeMessage::Ping(sent_us),
                                    )
                                    .await
                                    {
                                        if !is_graceful_quic_close(&c_conn) {
                                            let _ = c_err.send(err).await;
                                        }
                                        break;
                                    }
                                }
                                item_opt = q_ctrl_rx.recv() => {
                                    let Some(item) = item_opt else {
                                        break;
                                    };
                                    let res = match item {
                                        QuicClientCtrlItem::Message(m) => {
                                            write_native_message(&mut ctrl_send, &m).await
                                        }
                                        QuicClientCtrlItem::ClipboardImage(img) => {
                                            write_clipboard_image_set(&mut ctrl_send, &img).await
                                        }
                                    };
                                    if let Err(err) = res {
                                        if !is_graceful_quic_close(&c_conn) {
                                            let _ = c_err.send(err).await;
                                        }
                                        break;
                                    }
                                }
                            }
                        }
                        let _ = ctrl_send.finish();
                    }));
                }

                // Input Uni lane writer (+25, reads directly from `input_rx` so Control/Bulk
                // backpressure can NEVER stall interactive mouse/key/touch/pen/gamepad input!)
                {
                    let i_conn = conn.clone();
                    let i_err = q_err_tx.clone();
                    let i_sub_list = writer_subscribed_list.clone();
                    let i_sub_gen = writer_subscribed_gen.clone();
                    let i_video_cfg = writer_video_cfg.clone();
                    let mut stop_rx = sub_stop_rx.clone();
                    lane_writers.push(tokio::spawn(async move {
                        let mut input_stream: Option<QuicSendStream> = None;
                        let mut i_state = CoalesceInputState::default();
                        'input_lane: loop {
                            let cmd = tokio::select! {
                                biased;
                                _ = wait_watch_true_or_closed(&mut stop_rx) => {
                                    break;
                                }
                                opt = input_rx.recv() => match opt {
                                    Some(c) => c,
                                    None => break,
                                },
                            };
                            let mut pending = coalesce_native_outbound(cmd, &mut input_rx, i_state);
                            for slot in &mut pending {
                                let Some(item) = slot.take() else { continue };
                                let ConvertedOutbound::Message(msg) = convert_outbound_to_wire(
                                    item,
                                    outbound_caps,
                                    &mut i_state,
                                    &i_sub_list,
                                    &i_sub_gen,
                                    &i_video_cfg,
                                ) else {
                                    continue;
                                };
                                if client_outbound_lane_for_message(&msg) != Some(QuicLaneId::Input) {
                                    continue;
                                }
                                if input_stream.is_none() {
                                    match i_conn.open_uni().await {
                                        Ok(mut s) => {
                                            if let Err(err) =
                                                write_lane_header(&mut s, QuicLaneId::Input).await
                                            {
                                                if !is_graceful_quic_close(&i_conn) {
                                                    let _ = i_err.send(err).await;
                                                }
                                                break 'input_lane;
                                            }
                                            input_stream = Some(s);
                                        }
                                        Err(err) => {
                                            if !is_graceful_quic_close(&i_conn) {
                                                let _ = i_err
                                                    .send(format!("QUIC Input open_uni failed: {err}"))
                                                    .await;
                                            }
                                            break 'input_lane;
                                        }
                                    }
                                }
                                if let Some(ref mut s) = input_stream
                                    && let Err(err) = write_native_message(s, &msg).await
                                {
                                    if !is_graceful_quic_close(&i_conn) {
                                        let _ = i_err.send(err).await;
                                    }
                                    break 'input_lane;
                                }
                            }
                        }
                        if let Some(mut s) = input_stream {
                            let _ = s.finish();
                        }
                    }));
                }

                // Shell Bidi lane writer (priority 0, lazily opened on first ShellControl/ShellInput)
                {
                    let s_conn = conn.clone();
                    let s_err = q_err_tx.clone();
                    let mut stop_rx = sub_stop_rx.clone();
                    let mut shell_recv_tx_slot = Some(quic_shell_recv_tx);
                    lane_writers.push(tokio::spawn(async move {
                        let mut shell_send: Option<QuicSendStream> = None;
                        let mut ctrl_closed = false;
                        loop {
                            if ctrl_closed && shell_in_closed {
                                break;
                            }
                            let msg = tokio::select! {
                                biased;
                                _ = wait_watch_true_or_closed(&mut stop_rx) => {
                                    break;
                                }
                                opt = q_shell_ctrl_rx.recv(), if !ctrl_closed => match opt {
                                    Some(m) => *m,
                                    None => {
                                        ctrl_closed = true;
                                        continue;
                                    }
                                },
                                opt = shell_in_rx.recv(), if !shell_in_closed => match opt {
                                    Some(io) => {
                                        if !outbound_caps.remote_shell_and_owner {
                                            continue;
                                        }
                                        NativeMessage::ShellInput(io)
                                    }
                                    None => {
                                        shell_in_closed = true;
                                        continue;
                                    }
                                },
                            };
                            if shell_send.is_none() {
                                match s_conn.open_bi().await {
                                    Ok((mut send, recv)) => {
                                        if let Err(err) =
                                            write_lane_header(&mut send, QuicLaneId::Shell).await
                                        {
                                            if !is_graceful_quic_close(&s_conn) {
                                                let _ = s_err.send(err).await;
                                            }
                                            break;
                                        }
                                        if let Some(tx) = shell_recv_tx_slot.take() {
                                            let _ = tx.send(recv);
                                        }
                                        shell_send = Some(send);
                                    }
                                    Err(err) => {
                                        if !is_graceful_quic_close(&s_conn) {
                                            let _ = s_err
                                                .send(format!("QUIC Shell open_bi failed: {err}"))
                                                .await;
                                        }
                                        break;
                                    }
                                }
                            }
                            if let Some(ref mut s) = shell_send
                                && let Err(err) = write_native_message(s, &msg).await
                            {
                                if !is_graceful_quic_close(&s_conn) {
                                    let _ = s_err.send(err).await;
                                }
                                break;
                            }
                        }
                        if let Some(mut s) = shell_send {
                            let _ = s.finish();
                        }
                    }));
                }

                // Bulk Bidi lane writer (lowest priority -10): isolates both v2 FileChunkUpload
                // and legacy v1 FileUpload (`0x25`) from interactive Control & Input lanes.
                {
                    let b_conn = conn.clone();
                    let b_err = q_err_tx.clone();
                    let mut stop_rx = sub_stop_rx.clone();
                    let mut b_send_opt = quic_bulk_send_init;
                    let mut bulk_recv_tx_slot = quic_bulk_recv_tx_lazy;
                    let mut legacy_closed = false;
                    lane_writers.push(tokio::spawn(async move {
                        loop {
                            if legacy_closed && bulk_closed {
                                break;
                            }
                            let msg = tokio::select! {
                                biased;
                                _ = wait_watch_true_or_closed(&mut stop_rx) => {
                                    break;
                                }
                                opt = q_bulk_rx.recv(), if !legacy_closed => match opt {
                                    Some(m) => *m,
                                    None => {
                                        legacy_closed = true;
                                        continue;
                                    }
                                },
                                opt = bulk_rx.recv(), if !bulk_closed => match opt {
                                    Some(chunk) => {
                                        if !outbound_caps.file_transfer_v2 {
                                            continue;
                                        }
                                        NativeMessage::FileChunkUpload(chunk)
                                    }
                                    None => {
                                        bulk_closed = true;
                                        continue;
                                    }
                                },
                            };
                            if b_send_opt.is_none() {
                                match b_conn.open_bi().await {
                                    Ok((mut send, recv)) => {
                                        if let Err(err) =
                                            write_lane_header(&mut send, QuicLaneId::Bulk).await
                                        {
                                            if !is_graceful_quic_close(&b_conn) {
                                                let _ = b_err.send(err).await;
                                            }
                                            break;
                                        }
                                        if let Some(tx) = bulk_recv_tx_slot.take() {
                                            let _ = tx.send(recv);
                                        }
                                        b_send_opt = Some(send);
                                    }
                                    Err(err) => {
                                        if !is_graceful_quic_close(&b_conn) {
                                            let _ = b_err
                                                .send(format!("QUIC Bulk open_bi failed: {err}"))
                                                .await;
                                        }
                                        break;
                                    }
                                }
                            }
                            if let Some(ref mut s) = b_send_opt
                                && let Err(err) = write_native_message(s, &msg).await
                            {
                                if !is_graceful_quic_close(&b_conn) {
                                    let _ = b_err.send(err).await;
                                }
                                break;
                            }
                        }
                        if let Some(mut s) = b_send_opt {
                            let _ = s.finish();
                        }
                    }));
                }

                // Outbound command coalescer & lane router
                let mut fatal_err: Option<String> = None;
                let mut local_close_requested = false;
                loop {
                    tokio::select! {
                        biased;
                        _ = wait_watch_true_or_closed(&mut writer_shutdown) => {
                            local_close_requested = true;
                            break;
                        }
                        err_opt = q_err_rx.recv() => {
                            if let Some(err) = err_opt {
                                fatal_err = Some(err);
                            }
                            break;
                        }
                        maybe_out = out_rx.recv() => {
                            let Some(cmd) = maybe_out else {
                                local_close_requested = true;
                                break;
                            };
                            let mut pending =
                                coalesce_native_outbound(cmd, &mut out_rx, input_state);
                            let mut should_close = false;
                            for slot in &mut pending {
                                let Some(item) = slot.take() else { continue };
                                let send_ok = match convert_outbound_to_wire(
                                    item,
                                    outbound_caps,
                                    &mut input_state,
                                    &writer_subscribed_list,
                                    &writer_subscribed_gen,
                                    &writer_video_cfg,
                                ) {
                                    ConvertedOutbound::Skip => true,
                                    ConvertedOutbound::Close => {
                                        local_close_requested = true;
                                        should_close = true;
                                        break;
                                    }
                                    ConvertedOutbound::ClipboardImage(img) => {
                                        send_quic_lane_or_abort(
                                            &q_ctrl_tx,
                                            QuicClientCtrlItem::ClipboardImage(img),
                                            &mut writer_shutdown,
                                            &mut q_err_rx,
                                            &mut fatal_err,
                                        )
                                        .await
                                    }
                                    ConvertedOutbound::Message(wire_msg) => {
                                        match client_outbound_lane_for_message(&wire_msg) {
                                            Some(QuicLaneId::Control) => {
                                                send_quic_lane_or_abort(
                                                    &q_ctrl_tx,
                                                    QuicClientCtrlItem::Message(wire_msg),
                                                    &mut writer_shutdown,
                                                    &mut q_err_rx,
                                                    &mut fatal_err,
                                                )
                                                .await
                                            }
                                            Some(QuicLaneId::Shell) => {
                                                send_quic_lane_or_abort(
                                                    &q_shell_ctrl_tx,
                                                    wire_msg,
                                                    &mut writer_shutdown,
                                                    &mut q_err_rx,
                                                    &mut fatal_err,
                                                )
                                                .await
                                            }
                                            Some(QuicLaneId::Bulk) => {
                                                send_quic_lane_or_abort(
                                                    &q_bulk_tx,
                                                    wire_msg,
                                                    &mut writer_shutdown,
                                                    &mut q_err_rx,
                                                    &mut fatal_err,
                                                )
                                                .await
                                            }
                                            _ => true,
                                        }
                                    }
                                };
                                if !send_ok {
                                    should_close = true;
                                    break;
                                }
                            }
                            if should_close {
                                break;
                            }
                        }
                    }
                }
                let _ = sub_stop_tx.send(true);
                drop(q_ctrl_tx);
                drop(q_shell_ctrl_tx);
                drop(q_bulk_tx);
                lane_writers.finish_or_abort(Duration::from_millis(80)).await;
                // Only close the QUIC connection locally on client-initiated close so a racing
                // write failure during host-initiated kick/revoke/shutdown never tears down `conn`
                // before `reader_task` finishes draining `0x19 DisconnectNotice`.
                if local_close_requested && fatal_err.is_none() && !is_graceful_quic_close(&conn) {
                    conn.close(
                        QuicVarInt::from_u32(QUIC_ERR_GRACEFUL_CLOSE),
                        b"client closed",
                    );
                }
                if let Some(err) = fatal_err {
                    Err(err)
                } else {
                    Ok(())
                }
            }
        }
    });

    // Dedicated cancel-safe reader task: on TCP reads from the single TLS stream; on QUIC
    // multiplexes Control + Media Uni while Audio datagrams/Uni, Shell Bidi, and Bulk Bidi bypass
    // the video loop directly into their lock-free sinks for zero cross-lane head-of-line blocking!
    let reader_ev_tx = ev_tx.clone();
    let reader_shutdown = shutdown_rx.clone();
    let mut reader_net_rx = network_changed_rx.clone();
    let _ = reader_net_rx.borrow_and_update();
    let reader_last_ping_us = last_ping_us.clone();
    let reader_pending_ui_reqs = pending_ui_reqs.clone();
    let reader_pending_window_control = pending_window_control_reqs.clone();
    let reader_pending_file_list = pending_file_list_reqs.clone();
    let reader_pending_file_browser = pending_file_browser_reqs.clone();
    let reader_pending_power = pending_power_reqs.clone();
    let reader_pending_display = pending_display_reqs.clone();
    let reader_transfer_sinks = active_transfer_sinks.clone();
    let reader_primary_mon = active_primary_mon.clone();
    let reader_subscribed_list = subscribed_monitors_list.clone();
    let reader_subscribed_gen = subscribed_monitors_gen.clone();
    let reader_video_cfg = last_configured_video_cfg.clone();
    let external_video = options.external_video;
    let gamepad_status_sink = options.gamepad_status_sink;
    let reader_quic_conn = quic_conn.clone();
    let reader_extra_rx_bytes = quic_extra_rx_bytes.clone();
    let reader_extra_audio_bytes = quic_extra_audio_bytes.clone();

    let mut inbound_source = match reader {
        ClientControlRead::Tcp(tcp_reader) => ClientInboundSource::Tcp(tcp_reader),
        ClientControlRead::Quic(mut ctrl_recv) => {
            let conn = quic_conn.expect("quic_conn present for Quic reader");
            let (ctrl_in_tx, ctrl_in_rx) = mpsc::channel::<(NativeMessage, usize)>(32);
            let (media_in_tx, media_in_rx) = mpsc::channel::<(NativeMessage, usize)>(4);
            let (lane_err_tx, lane_err_rx) = mpsc::channel::<String>(4);
            let mut lane_tasks = ClientAbortOnDrop::new();

            // Lane 1: Control bidi inbound reader
            {
                let c_conn = conn.clone();
                let c_err = lane_err_tx.clone();
                lane_tasks.push(tokio::spawn(async move {
                    loop {
                        match read_native_message_or_eof_with_size(
                            &mut ctrl_recv,
                            MAX_NATIVE_PACKET_BYTES,
                        )
                        .await
                        {
                            Ok(None) => break,
                            Ok(Some((msg, wire_bytes))) => {
                                if !is_allowed_on_host_to_client_lane(QuicLaneId::Control, &msg) {
                                    c_conn.close(
                                        QuicVarInt::from_u32(QUIC_ERR_DISALLOWED_MESSAGE),
                                        b"disallowed host control message",
                                    );
                                    let _ = c_err
                                        .send("Host sent disallowed message on QUIC Control lane".into())
                                        .await;
                                    break;
                                }
                                if ctrl_in_tx.send((msg, wire_bytes)).await.is_err() {
                                    break;
                                }
                            }
                            Err(err) => {
                                if !is_graceful_quic_close(&c_conn) {
                                    let _ = c_err.send(err).await;
                                }
                                break;
                            }
                        }
                    }
                }));
            }

            // Host-initiated Uni lane acceptor: Media (0x03) and optional fallback Audio (0x04)
            {
                let u_conn = conn.clone();
                let u_err = lane_err_tx.clone();
                let u_audio_sink = audio_sink.clone();
                let u_recording_tap = recording_tap.clone();
                let u_rx_bytes = quic_extra_rx_bytes.clone();
                let u_audio_bytes = quic_extra_audio_bytes.clone();
                lane_tasks.push(tokio::spawn(async move {
                    let mut media_opened = false;
                    let mut audio_opened = false;
                    let mut child_readers = ClientAbortOnDrop::new();
                    loop {
                        let Ok(mut recv) = u_conn.accept_uni().await else {
                            break;
                        };
                        let lane = match tokio::time::timeout(
                            Duration::from_secs(5),
                            read_lane_header(&mut recv),
                        )
                        .await
                        {
                            Ok(Ok(l)) => l,
                            Ok(Err(err)) => {
                                if !is_graceful_quic_close(&u_conn) {
                                    u_conn.close(
                                        QuicVarInt::from_u32(QUIC_ERR_INVALID_LANE),
                                        b"invalid host uni lane header",
                                    );
                                    let _ = u_err.send(err).await;
                                }
                                break;
                            }
                            Err(_) => {
                                u_conn.close(
                                    QuicVarInt::from_u32(QUIC_ERR_INVALID_LANE),
                                    b"host uni lane header timeout",
                                );
                                let _ = u_err
                                    .send("Timed out reading host QUIC uni lane header".into())
                                    .await;
                                break;
                            }
                        };
                        match lane {
                            QuicLaneId::Media if !media_opened => {
                                media_opened = true;
                                let m_conn = u_conn.clone();
                                let m_tx = media_in_tx.clone();
                                let m_err = u_err.clone();
                                child_readers.push(tokio::spawn(async move {
                                    let mut r = BufReader::with_capacity(64 * 1024, recv);
                                    loop {
                                        match read_native_message_or_eof_with_size(
                                            &mut r,
                                            MAX_NATIVE_PACKET_BYTES,
                                        )
                                        .await
                                        {
                                            Ok(None) => break,
                                            Ok(Some((msg, wire_bytes))) => {
                                                if !is_allowed_on_host_to_client_lane(
                                                    QuicLaneId::Media,
                                                    &msg,
                                                ) {
                                                    m_conn.close(
                                                        QuicVarInt::from_u32(
                                                            QUIC_ERR_DISALLOWED_MESSAGE,
                                                        ),
                                                        b"disallowed host media message",
                                                    );
                                                    let _ = m_err
                                                        .send(
                                                            "Host sent disallowed message on QUIC Media lane"
                                                                .into(),
                                                        )
                                                        .await;
                                                    break;
                                                }
                                                if m_tx.send((msg, wire_bytes)).await.is_err() {
                                                    break;
                                                }
                                            }
                                            Err(err) => {
                                                if !is_graceful_quic_close(&m_conn) {
                                                    let _ = m_err.send(err).await;
                                                }
                                                break;
                                            }
                                        }
                                    }
                                }));
                            }
                            QuicLaneId::Audio if !audio_opened => {
                                audio_opened = true;
                                let a_conn = u_conn.clone();
                                let a_err = u_err.clone();
                                let a_sink = u_audio_sink.clone();
                                let a_tap = u_recording_tap.clone();
                                let a_rx = u_rx_bytes.clone();
                                let a_ab = u_audio_bytes.clone();
                                child_readers.push(tokio::spawn(async move {
                                    let mut r = BufReader::with_capacity(16 * 1024, recv);
                                    loop {
                                        match read_native_message_or_eof_with_size(
                                            &mut r,
                                            MAX_NATIVE_PACKET_BYTES,
                                        )
                                        .await
                                        {
                                            Ok(None) => break,
                                            Ok(Some((msg, wire_bytes))) => {
                                                if !is_allowed_on_host_to_client_lane(
                                                    QuicLaneId::Audio,
                                                    &msg,
                                                ) {
                                                    a_conn.close(
                                                        QuicVarInt::from_u32(
                                                            QUIC_ERR_DISALLOWED_MESSAGE,
                                                        ),
                                                        b"disallowed host audio message",
                                                    );
                                                    let _ = a_err
                                                        .send(
                                                            "Host sent disallowed message on QUIC Audio lane"
                                                                .into(),
                                                        )
                                                        .await;
                                                    break;
                                                }
                                                a_rx.fetch_add(
                                                    wire_bytes as u64,
                                                    Ordering::Relaxed,
                                                );
                                                a_ab.fetch_add(
                                                    wire_bytes as u64,
                                                    Ordering::Relaxed,
                                                );
                                                if host_audio_supported
                                                    && let NativeMessage::AudioFrame(audio_frame) =
                                                        msg
                                                {
                                                    if audio_frame.codec == AudioCodec::Opus
                                                        && let Some(ref tap) = a_tap
                                                    {
                                                        tap.try_push_audio(
                                                            audio_frame.sample_rate,
                                                            audio_frame.channels,
                                                            &audio_frame.payload,
                                                        );
                                                    }
                                                    if let Some(ref sink) = a_sink {
                                                        sink.try_push(audio_frame);
                                                    }
                                                }
                                            }
                                            Err(err) => {
                                                if !is_graceful_quic_close(&a_conn) {
                                                    let _ = a_err.send(err).await;
                                                }
                                                break;
                                            }
                                        }
                                    }
                                }));
                            }
                            other => {
                                u_conn.close(
                                    QuicVarInt::from_u32(QUIC_ERR_INVALID_LANE),
                                    b"unexpected or duplicate host uni lane",
                                );
                                let _ = u_err
                                    .send(format!(
                                        "Unexpected or duplicate host QUIC uni lane: {other:?}"
                                    ))
                                    .await;
                                break;
                            }
                        }
                    }
                    drop(child_readers);
                }));
            }

            // Reject unsolicited host-initiated bidi streams
            {
                let b_conn = conn.clone();
                let b_err = lane_err_tx.clone();
                lane_tasks.push(tokio::spawn(async move {
                    if b_conn.accept_bi().await.is_ok() {
                        b_conn.close(
                            QuicVarInt::from_u32(QUIC_ERR_INVALID_LANE),
                            b"unexpected host bidi stream",
                        );
                        let _ = b_err
                            .send("Host opened unexpected QUIC bidirectional stream".into())
                            .await;
                    }
                }));
            }

            // Unreliable QUIC Audio Datagram reader (zero HOL blocking, direct to AudioSinkSlot)
            {
                let d_conn = conn.clone();
                let d_err = lane_err_tx.clone();
                let d_sink = audio_sink.clone();
                let d_tap = recording_tap.clone();
                let d_rx = quic_extra_rx_bytes.clone();
                let d_ab = quic_extra_audio_bytes.clone();
                lane_tasks.push(tokio::spawn(async move {
                    let mut bad_datagrams: u32 = 0;
                    loop {
                        let Ok(dgram) = d_conn.read_datagram().await else {
                            break;
                        };
                        let dlen = dgram.len() as u64;
                        match decode_audio_datagram(&dgram) {
                            Ok(audio_frame) => {
                                bad_datagrams = 0;
                                d_rx.fetch_add(dlen, Ordering::Relaxed);
                                d_ab.fetch_add(dlen, Ordering::Relaxed);
                                if host_audio_supported {
                                    if audio_frame.codec == AudioCodec::Opus
                                        && let Some(ref tap) = d_tap
                                    {
                                        tap.try_push_audio(
                                            audio_frame.sample_rate,
                                            audio_frame.channels,
                                            &audio_frame.payload,
                                        );
                                    }
                                    if let Some(ref sink) = d_sink {
                                        sink.try_push(audio_frame);
                                    }
                                }
                            }
                            Err(err) => {
                                bad_datagrams = bad_datagrams.saturating_add(1);
                                tracing::debug!("Ignored malformed QUIC audio datagram: {err}");
                                if bad_datagrams >= 16 {
                                    d_conn.close(
                                        QuicVarInt::from_u32(QUIC_ERR_PROTOCOL_ERROR),
                                        b"repeated invalid datagrams",
                                    );
                                    let _ = d_err
                                        .send(format!(
                                            "Host sent repeated invalid QUIC datagrams: {err}"
                                        ))
                                        .await;
                                    break;
                                }
                            }
                        }
                    }
                }));
            }

            // Lane 5: Shell Bidi inbound reader (strict FIFO Opened -> Output* -> Exited/Error)
            {
                let s_conn = conn.clone();
                let s_err = lane_err_tx.clone();
                let s_sink = shell_sink.clone();
                let s_rx_bytes = quic_extra_rx_bytes.clone();
                lane_tasks.push(tokio::spawn(async move {
                    let Ok(shell_recv) = quic_shell_recv_rx.await else {
                        return;
                    };
                    let mut r = BufReader::with_capacity(32 * 1024, shell_recv);
                    loop {
                        match read_native_message_or_eof_with_size(&mut r, MAX_NATIVE_PACKET_BYTES)
                            .await
                        {
                            Ok(None) => break,
                            Ok(Some((msg, wire_bytes))) => {
                                if !is_allowed_on_host_to_client_lane(QuicLaneId::Shell, &msg) {
                                    s_conn.close(
                                        QuicVarInt::from_u32(QUIC_ERR_DISALLOWED_MESSAGE),
                                        b"disallowed host shell message",
                                    );
                                    let _ = s_err
                                        .send("Host sent disallowed message on QUIC Shell lane".into())
                                        .await;
                                    break;
                                }
                                s_rx_bytes.fetch_add(wire_bytes as u64, Ordering::Relaxed);
                                if !host_remote_shell_supported || !host_is_owner_token {
                                    continue;
                                }
                                match msg {
                                    NativeMessage::ShellOutput(io) => {
                                        if let Some(ref sink) = s_sink {
                                            sink.publish(RemoteShellUpdate::Output {
                                                shell_id: io.shell_id,
                                                data: io.data,
                                            });
                                        }
                                    }
                                    NativeMessage::ShellEvent(ev) => {
                                        if let Some(ref sink) = s_sink {
                                            match ev.sanitized() {
                                                ShellEventPayload::Opened {
                                                    shell_id,
                                                    shell_kind,
                                                    shell_label,
                                                    cwd,
                                                } => sink.publish(RemoteShellUpdate::Opened {
                                                    shell_id,
                                                    shell_kind,
                                                    shell_label,
                                                    cwd,
                                                }),
                                                ShellEventPayload::Exited {
                                                    shell_id,
                                                    exit_code,
                                                    reason,
                                                } => sink.publish(RemoteShellUpdate::Exited {
                                                    shell_id,
                                                    exit_code,
                                                    reason,
                                                }),
                                                ShellEventPayload::Error { shell_id, message } => {
                                                    sink.publish(RemoteShellUpdate::Error {
                                                        shell_id,
                                                        message,
                                                    });
                                                }
                                                ShellEventPayload::PolicyChanged { .. } => {}
                                            }
                                        }
                                    }
                                    _ => {}
                                }
                            }
                            Err(err) => {
                                if !is_graceful_quic_close(&s_conn) {
                                    let _ = s_err.send(err).await;
                                }
                                break;
                            }
                        }
                    }
                }));
            }

            // Lane 6: Bulk Bidi inbound reader (strict FIFO Download Accepted -> Chunks* -> Completed)
            {
                let bk_conn = conn;
                let bk_err = lane_err_tx;
                let bk_sinks = reader_transfer_sinks.clone();
                let bk_rx_bytes = quic_extra_rx_bytes;
                lane_tasks.push(tokio::spawn(async move {
                    let Ok(bulk_recv) = quic_bulk_recv_rx.await else {
                        return;
                    };
                    let mut r = BufReader::with_capacity(64 * 1024, bulk_recv);
                    loop {
                        match read_native_message_or_eof_with_size(&mut r, MAX_NATIVE_PACKET_BYTES)
                            .await
                        {
                            Ok(None) => break,
                            Ok(Some((msg, wire_bytes))) => {
                                if !is_allowed_on_host_to_client_lane(QuicLaneId::Bulk, &msg) {
                                    bk_conn.close(
                                        QuicVarInt::from_u32(QUIC_ERR_DISALLOWED_MESSAGE),
                                        b"disallowed host bulk message",
                                    );
                                    let _ = bk_err
                                        .send("Host sent disallowed message on QUIC Bulk lane".into())
                                        .await;
                                    break;
                                }
                                bk_rx_bytes.fetch_add(wire_bytes as u64, Ordering::Relaxed);
                                if !host_file_transfer_v2_supported {
                                    continue;
                                }
                                match msg {
                                    NativeMessage::FileChunkData(chunk) => {
                                        let tid = chunk.transfer_id;
                                        let tx = bk_sinks
                                            .lock()
                                            .unwrap_or_else(|e| e.into_inner())
                                            .get(&tid)
                                            .cloned();
                                        if let Some(tx) = tx
                                            && tx
                                                .send(FileTransferWireMessage::Chunk(chunk))
                                                .await
                                                .is_err()
                                        {
                                            bk_sinks
                                                .lock()
                                                .unwrap_or_else(|e| e.into_inner())
                                                .remove(&tid);
                                        }
                                    }
                                    NativeMessage::FileTransferEvent(evt) => {
                                        let clean = evt.sanitized();
                                        let tid = clean.transfer_id;
                                        let tx = bk_sinks
                                            .lock()
                                            .unwrap_or_else(|e| e.into_inner())
                                            .get(&tid)
                                            .cloned();
                                        if let Some(tx) = tx
                                            && tx
                                                .send(FileTransferWireMessage::Event(clean))
                                                .await
                                                .is_err()
                                        {
                                            bk_sinks
                                                .lock()
                                                .unwrap_or_else(|e| e.into_inner())
                                                .remove(&tid);
                                        }
                                    }
                                    _ => {}
                                }
                            }
                            Err(err) => {
                                if !is_graceful_quic_close(&bk_conn) {
                                    let _ = bk_err.send(err).await;
                                }
                                break;
                            }
                        }
                    }
                }));
            }

            ClientInboundSource::Quic {
                ctrl_rx: ctrl_in_rx,
                media_rx: media_in_rx,
                lane_err_rx,
                pending_lane_err: None,
                ctrl_closed: false,
                media_closed: false,
                lane_err_closed: false,
                _lane_tasks: lane_tasks,
            }
        }
    };

    let reader_task = tokio::spawn(async move {
        struct SecondaryMonitorState {
            rgba_buf: Arc<Vec<u8>>,
            spare_video_buf: Option<Arc<Vec<u8>>>,
            width: u32,
            height: u32,
            seq: u64,
            consecutive_video_errs: u32,
            awaiting_keyframe_until: Option<Instant>,
            force_decoder_reinit: bool,
        }

        const MAX_SECONDARY_MONITORS: usize = MAX_SUBSCRIBED_MONITORS.saturating_sub(1);
        let compute_allowed_secondaries =
            |list_lock: &Arc<Mutex<Vec<u32>>>, primary_mon: u32| -> Vec<u32> {
                let guard = list_lock.lock().unwrap_or_else(|e| e.into_inner());
                let mut out = Vec::with_capacity(MAX_SECONDARY_MONITORS);
                for &m in guard.iter() {
                    if m != primary_mon && !out.contains(&m) {
                        out.push(m);
                        if out.len() >= MAX_SECONDARY_MONITORS {
                            break;
                        }
                    }
                }
                out
            };

        let mut decode_scratch = FrameDecodeScratch::default();
        // Per-monitor secondary RGBA framebuffers & video decode states (only allocated while
        // subscribed, deterministically capped at MAX_SUBSCRIBED_MONITORS - 1 = 3 so the primary
        // monitor can never be starved of a decoder slot, and pruned promptly on unsubscribe!).
        let mut secondary_states: HashMap<u32, SecondaryMonitorState> = HashMap::new();
        let mut seen_subscribed_gen: u64 = 0;
        let mut win_start = Instant::now();
        let mut win_frames: u32 = 0;
        let mut win_rx_bytes: u64 = 0;
        let mut win_audio_bytes: u64 = 0;
        let mut last_fps: f32 = 0.0;
        let mut last_rx_bps: u64 = 0;
        let mut last_audio_bps: u64 = 0;
        let mut has_completed_window = false;
        let mut last_rtt_ms: Option<u32> = None;
        let mut last_host_tel: Option<HostTelemetryPayload> = None;
        let mut next_display_wire_seq: u64 = 0;
        let mut video_decoder_worker: Option<VideoDecodeWorker> = None;
        let mut consecutive_video_decode_errs: u32 = 0;
        let mut video_fallback_requested = false;
        let mut hevc_stepdown_requested = false;
        let mut ignore_hevc_until: Option<Instant> = None;
        let mut last_active_video_codec: Option<ActiveVideoCodec> = None;
        let mut last_video_hw: Option<bool> = None;
        let mut last_video_encoder_name: Option<String> = None;
        let mut last_lossless_refinement = true;
        let mut last_hdr_tone_map = crate::desktop::hdr::HdrToneMapOperator::default();
        let mut force_decoder_reinit = false;
        let mut awaiting_video_keyframe_until: Option<Instant> = None;
        let mut last_decoder_base_diag: Option<String> = None;
        let mut last_decoder_emitted: Option<String> = None;
        let mut last_video_luma: Option<(f32, Instant)> = None;
        let mut last_polish_delta: Option<String> = None;
        let mut last_file_browser_allowed = host_file_browser_allowed;
        let mut reader_net_closed = false;
        let mut network_probe_deadline: Option<tokio::time::Instant> = None;

        loop {
            let idle_deadline = tokio::time::Instant::now() + Duration::from_secs(30);
            // Pin the inbound read future outside the inner select loop so a network-change
            // notification never cancels a partial TCP TLS frame read mid-header/payload.
            let next_msg_fut = inbound_source.next_message();
            tokio::pin!(next_msg_fut);
            let next_msg = loop {
                let effective_deadline = match network_probe_deadline {
                    Some(probe_dl) => probe_dl.min(idle_deadline),
                    None => idle_deadline,
                };
                tokio::select! {
                    biased;
                    res = reader_net_rx.changed(), if !reader_net_closed => {
                        if res.is_err() {
                            reader_net_closed = true;
                        } else {
                            let _ = *reader_net_rx.borrow_and_update();
                            // Arm a 2 s liveness probe so dead sockets after Wi-Fi ↔ 5G switch
                            // fail fast into reconnect instead of hanging for 30 s.
                            network_probe_deadline = Some(
                                tokio::time::Instant::now() + Duration::from_secs(2),
                            );
                        }
                    }
                    msg_res = &mut next_msg_fut => {
                        network_probe_deadline = None;
                        break msg_res;
                    }
                    _ = tokio::time::sleep_until(effective_deadline) => {
                        if is_watch_true_or_closed(&reader_shutdown) {
                            return Ok::<(), String>(());
                        }
                        if network_probe_deadline.is_some()
                            && tokio::time::Instant::now() < idle_deadline
                        {
                            return Err(
                                "Network path changed — host did not respond to migration probe."
                                    .into(),
                            );
                        }
                        return Err(
                            "Connection timed out (host stopped responding to keepalive)."
                                .into(),
                        );
                    }
                }
            };
            let (msg, wire_bytes) = match next_msg {
                Ok(Some(pair)) => {
                    if is_watch_true_or_closed(&reader_shutdown) {
                        return Ok::<(), String>(());
                    }
                    pair
                }
                Ok(None) => return Ok::<(), String>(()),
                Err(err) => {
                    if is_watch_true_or_closed(&reader_shutdown) {
                        return Ok::<(), String>(());
                    }
                    return Err(err);
                }
            };

            win_rx_bytes = win_rx_bytes
                .saturating_add(wire_bytes as u64)
                .saturating_add(reader_extra_rx_bytes.swap(0, Ordering::AcqRel));
            win_audio_bytes = win_audio_bytes
                .saturating_add(reader_extra_audio_bytes.swap(0, Ordering::AcqRel));
            let mut force_telemetry_emit = false;

            // Prune unsubscribed secondary buffers & MF decoder slots promptly whenever
            // SubscribeMonitors updates (bounded by the 2s Pong keepalive even on idle streams).
            let cur_sub_gen = reader_subscribed_gen.load(Ordering::Acquire);
            if cur_sub_gen != seen_subscribed_gen {
                seen_subscribed_gen = cur_sub_gen;
                let primary_mon_now = reader_primary_mon.load(Ordering::SeqCst);
                let allowed_secondaries =
                    compute_allowed_secondaries(&reader_subscribed_list, primary_mon_now);
                secondary_states.retain(|m, _| allowed_secondaries.contains(m));
                if let Some(ref worker) = video_decoder_worker {
                    let mut keep_monitors = Vec::with_capacity(1 + allowed_secondaries.len());
                    keep_monitors.push(primary_mon_now);
                    keep_monitors.extend(allowed_secondaries);
                    worker.prune_monitors(keep_monitors).await;
                }
            }

            match msg {
                NativeMessage::FrameUpdate(update) => {
                    let primary_mon = reader_primary_mon.load(Ordering::SeqCst);
                    if !secondary_states.is_empty() {
                        let allowed_secondaries =
                            compute_allowed_secondaries(&reader_subscribed_list, primary_mon);
                        secondary_states.retain(|m, _| allowed_secondaries.contains(m));
                    }
                    let is_primary =
                        !host_multi_monitor_supported || update.monitor_index == primary_mon;
                    // External hardware video path (mobile VideoToolbox / MediaCodec): when video
                    // mode is active and an ordered media sink or tile-overlay sink is registered,
                    // decode lossless text refinement tiles directly to GPU overlay patches.
                    if let Some(ref ext) = external_video
                        && (ext.ordered_media_sink.is_some() || ext.tile_overlay_sink.is_some())
                        && matches!(
                            last_active_video_codec,
                            Some(ActiveVideoCodec::H264 | ActiveVideoCodec::Hevc)
                        )
                    {
                        let mon_allowed = is_primary
                            || compute_allowed_secondaries(&reader_subscribed_list, primary_mon)
                                .contains(&update.monitor_index);
                        if mon_allowed {
                            let overlay = decode_frame_update_to_tile_overlay(&update)?;
                            if is_primary {
                                cur_w = overlay.frame_width;
                                cur_h = overlay.frame_height;
                                frame_seq += 1;
                                // Note: do NOT increment `win_frames` for lossless text polish
                                // patches on top of H.264/HEVC video so reported FPS reflects
                                // real video frame cadence rather than double-counting overlays.
                            }
                            if let Some(ref ordered) = ext.ordered_media_sink {
                                let _ = ordered.push(ExternalMediaFrame::TileOverlay(overlay));
                            } else if let Some(ref tile_sink) = ext.tile_overlay_sink {
                                let mut stop_rx = reader_shutdown.clone();
                                tokio::select! {
                                    biased;
                                    _ = wait_watch_true_or_closed(&mut stop_rx) => return Ok(()),
                                    _ = tile_sink.send(overlay) => {}
                                }
                            }
                        }
                    } else if is_primary {
                        let dst_buf = Arc::make_mut(&mut rgba_buf);
                        apply_frame_update_to_rgba_with_scratch(
                            dst_buf,
                            &mut cur_w,
                            &mut cur_h,
                            &update,
                            &mut decode_scratch,
                        )?;
                        // Compare sampled mean luma on full-screen polish frames vs the preceding
                        // VideoFrame so client range mismatches (e.g. Δ±12) vs VRR flicker (Δ~0)
                        // are immediately visible in Controls -> Video Codec.
                        if is_full_screen_polish_update(&update)
                            && let Some((v_luma, v_at)) = last_video_luma.take()
                            && v_at.elapsed() <= Duration::from_secs(2)
                            && let Some(l_luma) = sample_mean_luma_rgba(&rgba_buf, cur_w, cur_h)
                        {
                            let delta = l_luma - v_luma;
                            let delta_str = format!("V:{v_luma:.1} L:{l_luma:.1} Δ{delta:+.1}");
                            if let Some(ref base) = last_decoder_base_diag {
                                let combined = format!("{base} · {delta_str}");
                                if last_decoder_emitted.as_deref() != Some(combined.as_str())
                                    && reader_ev_tx
                                        .try_send(DirectNativeEvent::DecoderDiag(combined.clone()))
                                        .is_ok()
                                {
                                    last_decoder_emitted = Some(combined);
                                }
                            }
                            last_polish_delta = Some(delta_str);
                        }
                        frame_seq += 1;
                        if !matches!(
                            last_active_video_codec,
                            Some(ActiveVideoCodec::H264 | ActiveVideoCodec::Hevc)
                        ) {
                            win_frames = win_frames.saturating_add(1);
                        }
                        // Zero-copy publish via shared Arc; partial Tile updates CoW only when
                        // the previous frame is still retained downstream.
                        if let Ok(permit) = reader_ev_tx.try_reserve() {
                            let frame = Arc::new(RgbaFrame {
                                width: cur_w,
                                height: cur_h,
                                data: Arc::clone(&rgba_buf),
                                seq: frame_seq,
                            });
                            permit.send(DirectNativeEvent::Frame(frame));
                        }
                    } else {
                        let mon_idx = update.monitor_index;
                        let allowed_secondaries =
                            compute_allowed_secondaries(&reader_subscribed_list, primary_mon);
                        if allowed_secondaries.contains(&mon_idx)
                            && (secondary_states.contains_key(&mon_idx)
                                || secondary_states.len() < MAX_SECONDARY_MONITORS)
                        {
                            let entry = secondary_states
                                .entry(mon_idx)
                                .or_insert_with(|| SecondaryMonitorState {
                                    rgba_buf: Arc::new(Vec::new()),
                                    spare_video_buf: None,
                                    width: 0,
                                    height: 0,
                                    seq: 0,
                                    consecutive_video_errs: 0,
                                    awaiting_keyframe_until: None,
                                    force_decoder_reinit: false,
                                });
                            let dst_buf = Arc::make_mut(&mut entry.rgba_buf);
                            apply_frame_update_to_rgba_with_scratch(
                                dst_buf,
                                &mut entry.width,
                                &mut entry.height,
                                &update,
                                &mut decode_scratch,
                            )?;
                            entry.seq = entry.seq.wrapping_add(1);
                            if let Ok(permit) = reader_ev_tx.try_reserve() {
                                let frame = Arc::new(RgbaFrame {
                                    width: entry.width,
                                    height: entry.height,
                                    data: Arc::clone(&entry.rgba_buf),
                                    seq: entry.seq,
                                });
                                permit.send(DirectNativeEvent::MonitorFrame {
                                    monitor_index: mon_idx,
                                    frame,
                                });
                            }
                        }
                    }
                }
                NativeMessage::MonitorsChanged(mc) => {
                    let prev_primary =
                        reader_primary_mon.swap(mc.active_monitor, Ordering::SeqCst);
                    let primary_swapped = prev_primary != mc.active_monitor;
                    let allowed_secondaries =
                        compute_allowed_secondaries(&reader_subscribed_list, mc.active_monitor);
                    secondary_states.retain(|m, _| allowed_secondaries.contains(m));
                    if primary_swapped {
                        secondary_states.remove(&prev_primary);
                    }
                    // Switching monitors (even between identical resolutions, e.g. dual 1080p)
                    // starts a fresh Annex-B bitstream on BOTH the new primary AND the old primary
                    // if it transitions to a new secondary capture thread! Drop both swapped slots
                    // immediately so neither can ingest a new encoder's stream into stale DPB state.
                    force_decoder_reinit = true;
                    awaiting_video_keyframe_until = None;
                    last_video_luma = None;
                    if let Some(ref worker) = video_decoder_worker {
                        let mut keep = Vec::with_capacity(allowed_secondaries.len() + 1);
                        if !primary_swapped {
                            keep.push(mc.active_monitor);
                        }
                        for m in allowed_secondaries {
                            if !primary_swapped || m != prev_primary {
                                keep.push(m);
                            }
                        }
                        worker.prune_monitors(keep).await;
                    }
                    let mw = mc.width.clamp(1, MAX_NATIVE_FB_WIDTH);
                    let mh = mc.height.clamp(1, MAX_NATIVE_FB_HEIGHT);
                    let _ = reader_ev_tx
                        .send(DirectNativeEvent::MonitorsChanged {
                            monitors: mc.monitors,
                            active_monitor: mc.active_monitor,
                            width: mw,
                            height: mh,
                        })
                        .await;
                }
                NativeMessage::ClipboardUpdate(text) => {
                    let _ = reader_ev_tx.send(DirectNativeEvent::Clipboard(text)).await;
                }
                NativeMessage::ClipboardImageUpdate(img) => {
                    if host_clipboard_image_supported {
                        let _ = reader_ev_tx
                            .send(DirectNativeEvent::ClipboardImage(img))
                            .await;
                    }
                }
                NativeMessage::FileTransferAck(ack) => {
                    let _ = reader_ev_tx
                        .send(DirectNativeEvent::FileTransferAck {
                            filename: ack.filename,
                            ok: ack.ok,
                            saved_path: ack.saved_path,
                            error: ack.error,
                        })
                        .await;
                }
                NativeMessage::AudioFrame(audio_frame) => {
                    win_audio_bytes = win_audio_bytes.saturating_add(wire_bytes as u64);
                    if host_audio_supported {
                        if audio_frame.codec == AudioCodec::Opus
                            && let Some(ref tap) = recording_tap
                        {
                            tap.try_push_audio(
                                audio_frame.sample_rate,
                                audio_frame.channels,
                                &audio_frame.payload,
                            );
                        }
                        if let Some(ref sink) = audio_sink {
                            sink.try_push(audio_frame);
                        }
                    }
                }
                NativeMessage::AudioStatus(status) => {
                    if host_audio_supported {
                        let _ = reader_ev_tx
                            .send(DirectNativeEvent::AudioStatus {
                                allowed: status.allowed,
                                active: status.active,
                                message: normalize_audio_status_message(status.message),
                            })
                            .await;
                    }
                }
                NativeMessage::HostTelemetry(tel) => {
                    if host_telemetry_supported {
                        let had_host_tel = last_host_tel.is_some();
                        last_host_tel = Some(tel.sanitized());
                        // Force immediate emit only on the first HostTelemetry packet; subsequent
                        // updates ride the 1s window so a hostile/noisy host cannot flood repaints.
                        if !had_host_tel {
                            force_telemetry_emit = true;
                        }
                    }
                }
                NativeMessage::DisconnectNotice(notice) => {
                    let clean_reason = normalize_audio_status_message(Some(notice.reason))
                        .unwrap_or_else(|| "Session closed by host.".to_string());
                    if !notice.allow_reconnect {
                        return Err(format!("Disconnected by host: {clean_reason}"));
                    }
                    return Ok::<(), String>(());
                }
                NativeMessage::UiTreeResponse(resp) => {
                    if host_ui_automation_supported {
                        let tx = reader_pending_ui_reqs
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .remove(&resp.request_id);
                        if let Some(tx) = tx {
                            let _ = tx.send(resp.sanitized());
                        }
                    }
                }
                NativeMessage::WindowControlResponse(resp) => {
                    if host_window_control_supported {
                        let tx = reader_pending_window_control
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .remove(&resp.request_id);
                        if let Some(tx) = tx {
                            let _ = tx.send(resp.sanitized());
                        }
                    }
                }
                NativeMessage::HostUpdateStatus(status) => {
                    if host_remote_update_supported {
                        let _ = reader_ev_tx
                            .send(DirectNativeEvent::HostUpdateStatus(status.sanitized()))
                            .await;
                    }
                }
                NativeMessage::CursorShapeUpdate(cursor_update) => {
                    if host_cursor_shape_supported
                        && let Some(ref sink) = cursor_sink
                    {
                        match decode_cursor_shape_update(&cursor_update) {
                            Ok(shape) => sink.publish(Some(Arc::new(shape))),
                            Err(err) => {
                                tracing::debug!("Ignored invalid remote cursor shape packet: {err}");
                            }
                        }
                    }
                }
                NativeMessage::FileListResponse(resp) => {
                    if host_file_transfer_v2_supported {
                        let tx = reader_pending_file_list
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .remove(&resp.request_id);
                        if let Some(tx) = tx {
                            let _ = tx.send(resp.sanitized());
                        }
                    }
                }
                NativeMessage::FileChunkData(chunk) => {
                    if host_file_transfer_v2_supported {
                        let tid = chunk.transfer_id;
                        let tx = reader_transfer_sinks
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .get(&tid)
                            .cloned();
                        if let Some(tx) = tx
                            && tx.send(FileTransferWireMessage::Chunk(chunk)).await.is_err()
                        {
                            reader_transfer_sinks
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .remove(&tid);
                        }
                    }
                }
                NativeMessage::FileTransferEvent(evt) => {
                    if host_file_transfer_v2_supported {
                        let clean = evt.sanitized();
                        let tid = clean.transfer_id;
                        let tx = reader_transfer_sinks
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .get(&tid)
                            .cloned();
                        if let Some(tx) = tx
                            && tx.send(FileTransferWireMessage::Event(clean)).await.is_err()
                        {
                            reader_transfer_sinks
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .remove(&tid);
                        }
                    }
                }
                NativeMessage::PowerActionResult(res) => {
                    if host_power_actions_supported {
                        let clean = res.sanitized();
                        if clean.request_id == 0 {
                            if let Some(allowed) = clean.power_actions_allowed {
                                let _ = reader_ev_tx
                                    .send(DirectNativeEvent::PowerActionsPolicy(allowed))
                                    .await;
                            }
                        } else {
                            let tx = reader_pending_power
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .remove(&clean.request_id);
                            if let Some(tx) = tx {
                                let _ = tx.send(clean);
                            }
                        }
                    }
                }
                NativeMessage::DisplayModeResponse(resp) => {
                    if host_display_resize_supported {
                        next_display_wire_seq = next_display_wire_seq.saturating_add(1);
                        let wire_seq = next_display_wire_seq;
                        let clean = resp.sanitized();
                        let waiter = if clean.request_id != 0 {
                            reader_pending_display
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .remove(&clean.request_id)
                        } else {
                            None
                        };
                        if let Some(tx) = waiter {
                            let _ = tx.send((wire_seq, clean));
                        } else {
                            let _ = reader_ev_tx
                                .send(DirectNativeEvent::DisplayModeUpdate {
                                    seq: wire_seq,
                                    response: clean,
                                })
                                .await;
                        }
                    }
                }
                NativeMessage::PrivacyCurtainStatus(status) => {
                    if host_privacy_curtain_supported {
                        let _ = reader_ev_tx
                            .send(DirectNativeEvent::PrivacyCurtainStatus(status.sanitized()))
                            .await;
                    }
                }
                NativeMessage::AnnotationStatus(status) => {
                    if host_annotations_supported {
                        let _ = reader_ev_tx
                            .send(DirectNativeEvent::AnnotationStatus(status.sanitized()))
                            .await;
                    }
                }
                NativeMessage::SupportChatEvent(ev) => {
                    if host_support_chat_supported {
                        let _ = reader_ev_tx
                            .send(DirectNativeEvent::SupportChatEvent(ev.sanitized()))
                            .await;
                    }
                }
                NativeMessage::ShellOutput(io) => {
                    if host_remote_shell_supported
                        && host_is_owner_token
                        && let Some(ref sink) = shell_sink
                    {
                        sink.publish(RemoteShellUpdate::Output {
                            shell_id: io.shell_id,
                            data: io.data,
                        });
                    }
                }
                NativeMessage::ShellEvent(ev) => {
                    if host_remote_shell_supported {
                        let clean = ev.sanitized();
                        match clean {
                            ShellEventPayload::Opened {
                                shell_id,
                                shell_kind,
                                shell_label,
                                cwd,
                            } => {
                                if host_is_owner_token
                                    && let Some(ref sink) = shell_sink
                                {
                                    sink.publish(RemoteShellUpdate::Opened {
                                        shell_id,
                                        shell_kind,
                                        shell_label,
                                        cwd,
                                    });
                                }
                            }
                            ShellEventPayload::Exited {
                                shell_id,
                                exit_code,
                                reason,
                            } => {
                                if host_is_owner_token
                                    && let Some(ref sink) = shell_sink
                                {
                                    sink.publish(RemoteShellUpdate::Exited {
                                        shell_id,
                                        exit_code,
                                        reason,
                                    });
                                }
                            }
                            ShellEventPayload::PolicyChanged { allowed, message } => {
                                let effective_allowed = allowed && host_is_owner_token;
                                if let Some(ref sink) = shell_sink {
                                    sink.publish(RemoteShellUpdate::PolicyChanged {
                                        allowed: effective_allowed,
                                        message: message.clone(),
                                    });
                                }
                                let _ = reader_ev_tx
                                    .send(DirectNativeEvent::RemoteShellPolicy {
                                        allowed: effective_allowed,
                                        message,
                                    })
                                    .await;
                            }
                            ShellEventPayload::Error { shell_id, message } => {
                                if host_is_owner_token
                                    && let Some(ref sink) = shell_sink
                                {
                                    sink.publish(RemoteShellUpdate::Error { shell_id, message });
                                }
                            }
                        }
                    }
                }
                NativeMessage::FileBrowserResponse(resp) => {
                    if host_file_browser_supported {
                        let mut clean = resp.sanitized();
                        clean.allowed = clean.allowed && host_is_owner_token;
                        if clean.request_id == 0 || clean.allowed != last_file_browser_allowed {
                            last_file_browser_allowed = clean.allowed;
                            let _ = reader_ev_tx
                                .send(DirectNativeEvent::FileBrowserPolicy(clean.allowed))
                                .await;
                        }
                        if clean.request_id != 0 {
                            let tx = reader_pending_file_browser
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .remove(&clean.request_id);
                            if let Some(tx) = tx {
                                let _ = tx.send(clean);
                            }
                        }
                    }
                }
                NativeMessage::GamepadStatus(status) => {
                    if host_gamepad_supported && host_is_owner_token {
                        let clean = status.sanitized();
                        if clean.kind == GamepadStatusKind::Rumble {
                            if let Some(ref sink) = gamepad_status_sink {
                                sink.try_push(clean);
                            } else {
                                let _ = reader_ev_tx
                                    .try_send(DirectNativeEvent::GamepadStatus(clean));
                            }
                        } else {
                            if let Some(ref sink) = gamepad_status_sink {
                                sink.try_push(clean.clone());
                            }
                            let _ = reader_ev_tx
                                .send(DirectNativeEvent::GamepadStatus(clean))
                                .await;
                        }
                    }
                }
                NativeMessage::VideoCodecStatus(status) => {
                    if host_video_codec_supported {
                        let mut clean = status.sanitized();
                        clean.h264_supported &= host_video_h264_supported;
                        clean.hevc_supported &= host_video_hevc_supported;
                        let codec_changed = last_active_video_codec != Some(clean.active_codec);
                        let encoder_changed = codec_changed
                            || last_video_hw != Some(clean.hardware_accelerated)
                            || last_video_encoder_name != clean.encoder_name;
                        last_active_video_codec = Some(clean.active_codec);
                        last_video_hw = Some(clean.hardware_accelerated);
                        last_video_encoder_name = clean.encoder_name.clone();
                        last_lossless_refinement = clean.lossless_text_refinement;
                        last_hdr_tone_map = clean.hdr_tone_map;

                        if clean.active_codec == ActiveVideoCodec::Tiles {
                            // Zero-thread-in-Tile-mode invariant: immediately release decoder
                            // worker thread, per-monitor spare buffers, and DPB memory.
                            video_decoder_worker = None;
                            spare_video_buf = None;
                            for st in secondary_states.values_mut() {
                                st.spare_video_buf = None;
                                st.consecutive_video_errs = 0;
                                st.awaiting_keyframe_until = None;
                                st.force_decoder_reinit = false;
                            }
                            force_decoder_reinit = false;
                            awaiting_video_keyframe_until = None;
                            hevc_stepdown_requested = false;
                            ignore_hevc_until = None;
                            last_decoder_base_diag = None;
                            last_decoder_emitted = None;
                            last_video_luma = None;
                            last_polish_delta = None;
                        } else {
                            // Only reset error/fallback state when the active codec actually
                            // transitions — never on periodic 500 ms ABR bitrate updates!
                            if codec_changed {
                                video_fallback_requested = false;
                                consecutive_video_decode_errs = 0;
                                awaiting_video_keyframe_until = None;
                                for st in secondary_states.values_mut() {
                                    st.consecutive_video_errs = 0;
                                    st.awaiting_keyframe_until = None;
                                }
                                if clean.active_codec != ActiveVideoCodec::Hevc {
                                    hevc_stepdown_requested = false;
                                    ignore_hevc_until = None;
                                }
                            }
                            if encoder_changed {
                                force_decoder_reinit = true;
                            }
                            // Only force secondary decoder reinit when the codec itself changed;
                            // primary-only HW/SW encoder swaps must not interrupt healthy mid-GOP
                            // secondary streams (`VideoDecodeWorker` auto-reinits on codec/dim delta).
                            if codec_changed {
                                for st in secondary_states.values_mut() {
                                    st.force_decoder_reinit = true;
                                }
                            }
                        }
                        let _ = reader_ev_tx
                            .send(DirectNativeEvent::VideoCodecStatus(clean))
                            .await;
                    }
                }
                NativeMessage::VideoFrame(vf) => {
                    if last_active_video_codec == Some(ActiveVideoCodec::Tiles) {
                        // Over QUIC, `VideoCodecStatus(Tiles)` arrives on Control (+30) ahead of
                        // trailing `VideoFrame` packets still draining on Media (+10). Drop them
                        // so they never respawn `VideoDecodeWorker` after Tile-mode teardown!
                        continue;
                    }
                    let primary_mon = reader_primary_mon.load(Ordering::SeqCst);
                    let codec_allowed = match vf.codec {
                        ActiveVideoCodec::H264 => host_video_h264_supported,
                        ActiveVideoCodec::Hevc => host_video_hevc_supported,
                        ActiveVideoCodec::Tiles => false,
                    };
                    let is_primary = !host_multi_monitor_supported || vf.monitor_index == primary_mon;
                    if !host_video_codec_supported || !codec_allowed {
                        continue;
                    }
                    if !is_primary {
                        if !host_multi_monitor_video_supported {
                            continue;
                        }
                        let allowed_secondaries =
                            compute_allowed_secondaries(&reader_subscribed_list, primary_mon);
                        secondary_states.retain(|m, _| allowed_secondaries.contains(m));
                        if !allowed_secondaries.contains(&vf.monitor_index)
                            || (!secondary_states.contains_key(&vf.monitor_index)
                                && secondary_states.len() >= MAX_SECONDARY_MONITORS)
                        {
                            continue;
                        }
                    }
                    // After requesting an HEVC -> H.264 step-down, drop in-flight HEVC packets
                    // briefly so WAN buffers don't respawn a doomed HEVC decoder thread before the
                    // host switches to H.264. If HEVC still persists after the window, allow them
                    // through so the 5-error cap cleanly escalates to Tiles!
                    if let Some(until) = ignore_hevc_until {
                        if vf.codec != ActiveVideoCodec::Hevc || Instant::now() >= until {
                            ignore_hevc_until = None;
                        } else {
                            continue;
                        }
                    }

                    // External hardware video decoder hook (mobile VideoToolbox / MediaCodec):
                    // deliver raw Annex-B NAL access units directly without spawning `VideoDecodeWorker`.
                    if let Some(ref ext) = external_video {
                        if is_primary
                            && let Some(ref tap) = recording_tap
                        {
                            tap.try_push_video(
                                vf.monitor_index,
                                vf.codec,
                                vf.width,
                                vf.height,
                                vf.is_keyframe,
                                &vf.data,
                            );
                        }
                        if is_primary {
                            cur_w = vf.width;
                            cur_h = vf.height;
                            frame_seq += 1;
                            win_frames = win_frames.saturating_add(1);
                        }
                        let raw_frame = RawVideoFrame {
                            monitor_index: vf.monitor_index,
                            codec: vf.codec,
                            width: vf.width,
                            height: vf.height,
                            seq: vf.seq,
                            is_keyframe: vf.is_keyframe,
                            bitrate_kbps: vf.bitrate_kbps,
                            annex_b: vf.data,
                        };
                        if let Some(ref ordered) = ext.ordered_media_sink {
                            let _ = ordered.push(ExternalMediaFrame::Video(raw_frame));
                        } else {
                            let mut stop_rx = reader_shutdown.clone();
                            tokio::select! {
                                biased;
                                _ = wait_watch_true_or_closed(&mut stop_rx) => return Ok(()),
                                _ = ext.raw_video_sink.send(raw_frame) => {}
                            }
                        }
                    } else if !is_primary {
                        // Secondary monitor hardware/OS video decode with isolated DPB slot &
                        // independent error tracking (never disturbs primary monitor 0).
                        let mon_idx = vf.monitor_index;
                        let entry = secondary_states
                            .entry(mon_idx)
                            .or_insert_with(|| SecondaryMonitorState {
                                rgba_buf: Arc::new(Vec::new()),
                                spare_video_buf: None,
                                width: 0,
                                height: 0,
                                seq: 0,
                                consecutive_video_errs: 0,
                                awaiting_keyframe_until: None,
                                force_decoder_reinit: false,
                            });
                        if let Some(until) = entry.awaiting_keyframe_until {
                            if vf.is_keyframe {
                                entry.awaiting_keyframe_until = None;
                            } else if Instant::now() < until {
                                continue;
                            } else {
                                entry.awaiting_keyframe_until = None;
                            }
                        }
                        let worker = match video_decoder_worker.as_ref() {
                            Some(w) => w,
                            None => match VideoDecodeWorker::spawn() {
                                Ok(w) => video_decoder_worker.insert(w),
                                Err(err) => {
                                    tracing::warn!(
                                        "Failed spawning video decoder worker (monitor #{mon_idx}): {err}"
                                    );
                                    if !video_fallback_requested {
                                        video_fallback_requested = true;
                                        let saved_cfg = *reader_video_cfg
                                            .lock()
                                            .unwrap_or_else(|e| e.into_inner());
                                        let _ = internal_out_tx.send(
                                            NativeOutbound::VideoCodecConfig(
                                                VideoCodecConfigPayload {
                                                    mode: VideoCodecMode::Tiles,
                                                    lossless_text_refinement:
                                                        last_lossless_refinement,
                                                    hdr_tone_map: last_hdr_tone_map,
                                                    ..saved_cfg
                                                },
                                            ),
                                        );
                                        let _ = internal_out_tx
                                            .send(NativeOutbound::RequestKeyframe);
                                    }
                                    continue;
                                }
                            },
                        };
                        let rgba_in: Vec<u8> = if let Some(spare) = entry.spare_video_buf.take() {
                            Arc::try_unwrap(spare).unwrap_or_default()
                        } else {
                            Vec::new()
                        };
                        let reinit_this = std::mem::take(&mut entry.force_decoder_reinit);
                        let (decode_res, returned_buf, _diag_opt, worker_died) = worker
                            .decode_frame(
                                mon_idx,
                                vf.codec,
                                vf.width,
                                vf.height,
                                vf.data,
                                rgba_in,
                                reinit_this,
                            )
                            .await;
                        if worker_died {
                            video_decoder_worker = None;
                            force_decoder_reinit = false;
                        }
                        match decode_res {
                            Ok(Some(meta)) => {
                                let mut returned_buf = returned_buf;
                                if returned_buf.capacity() > returned_buf.len().saturating_mul(2) {
                                    returned_buf.shrink_to_fit();
                                }
                                let prev_buf =
                                    std::mem::replace(&mut entry.rgba_buf, Arc::new(returned_buf));
                                entry.spare_video_buf = Some(prev_buf);
                                entry.consecutive_video_errs = 0;
                                entry.width = meta.width;
                                entry.height = meta.height;
                                entry.seq = entry.seq.wrapping_add(1);
                                if let Ok(permit) = reader_ev_tx.try_reserve() {
                                    let frame = Arc::new(RgbaFrame {
                                        width: entry.width,
                                        height: entry.height,
                                        data: Arc::clone(&entry.rgba_buf),
                                        seq: entry.seq,
                                    });
                                    permit.send(DirectNativeEvent::MonitorFrame {
                                        monitor_index: mon_idx,
                                        frame,
                                    });
                                }
                            }
                            Ok(None) => {
                                if !returned_buf.is_empty() {
                                    entry.spare_video_buf = Some(Arc::new(returned_buf));
                                }
                            }
                            Err(err) => {
                                if !returned_buf.is_empty() {
                                    entry.spare_video_buf = Some(Arc::new(returned_buf));
                                }
                                entry.consecutive_video_errs =
                                    entry.consecutive_video_errs.saturating_add(1);
                                tracing::warn!(
                                    "Secondary monitor #{mon_idx} video decode error (#{}): {err}",
                                    entry.consecutive_video_errs
                                );
                                if entry.consecutive_video_errs == 1 {
                                    entry.awaiting_keyframe_until =
                                        Some(Instant::now() + Duration::from_millis(1500));
                                    let _ = internal_out_tx.send(NativeOutbound::RequestKeyframe);
                                } else if entry.consecutive_video_errs >= 5
                                    && !video_fallback_requested
                                {
                                    entry.consecutive_video_errs = 0;
                                    let saved_cfg = *reader_video_cfg
                                        .lock()
                                        .unwrap_or_else(|e| e.into_inner());
                                    if vf.codec == ActiveVideoCodec::Hevc
                                        && host_video_h264_supported
                                        && !hevc_stepdown_requested
                                    {
                                        hevc_stepdown_requested = true;
                                        entry.awaiting_keyframe_until = None;
                                        ignore_hevc_until =
                                            Some(Instant::now() + Duration::from_millis(1500));
                                        let _ = internal_out_tx.send(
                                            NativeOutbound::VideoCodecConfig(
                                                VideoCodecConfigPayload {
                                                    mode: VideoCodecMode::H264,
                                                    lossless_text_refinement:
                                                        last_lossless_refinement,
                                                    hdr_tone_map: last_hdr_tone_map,
                                                    ..saved_cfg
                                                },
                                            ),
                                        );
                                        let _ = internal_out_tx
                                            .send(NativeOutbound::RequestKeyframe);
                                    } else if last_active_video_codec
                                        .is_none_or(|c| c == vf.codec)
                                    {
                                        video_fallback_requested = true;
                                        entry.awaiting_keyframe_until = None;
                                        ignore_hevc_until = None;
                                        let _ = internal_out_tx.send(
                                            NativeOutbound::VideoCodecConfig(
                                                VideoCodecConfigPayload {
                                                    mode: VideoCodecMode::Tiles,
                                                    lossless_text_refinement:
                                                        last_lossless_refinement,
                                                    hdr_tone_map: last_hdr_tone_map,
                                                    ..saved_cfg
                                                },
                                            ),
                                        );
                                        let _ = internal_out_tx
                                            .send(NativeOutbound::RequestKeyframe);
                                    } else {
                                        // Secondary is streaming a different codec than healthy
                                        // primary (e.g. secondary SW H.264 while primary is HEVC):
                                        // recover this secondary monitor with a fresh IDR without
                                        // degrading the healthy primary display to Tiles.
                                        entry.force_decoder_reinit = true;
                                        entry.awaiting_keyframe_until =
                                            Some(Instant::now() + Duration::from_millis(1500));
                                        let _ = internal_out_tx
                                            .send(NativeOutbound::RequestKeyframe);
                                    }
                                }
                            }
                        }
                    } else {
                        // Tap primary-monitor raw Annex-B video straight into active zero-re-encode
                        // session recorder BEFORE decoding (single acquire atomic check when idle).
                        if let Some(ref tap) = recording_tap {
                            tap.try_push_video(
                                vf.monitor_index,
                                vf.codec,
                                vf.width,
                                vf.height,
                                vf.is_keyframe,
                                &vf.data,
                            );
                        }

                        // After requesting a recovery keyframe over WAN/Tailscale, skip in-flight
                        // P-frames until the IDR arrives (or 1.5s elapses) so transient decode hiccups
                        // don't trip the 5-error permanent fallback before the IDR crosses the link.
                        if let Some(until) = awaiting_video_keyframe_until {
                            if vf.is_keyframe {
                                awaiting_video_keyframe_until = None;
                            } else if Instant::now() < until {
                                continue;
                            } else {
                                awaiting_video_keyframe_until = None;
                            }
                        }
                        let worker = match video_decoder_worker.as_ref() {
                            Some(w) => w,
                            None => match VideoDecodeWorker::spawn() {
                                Ok(w) => video_decoder_worker.insert(w),
                                Err(err) => {
                                    tracing::warn!("Failed spawning video decoder worker: {err}");
                                    if !video_fallback_requested {
                                        video_fallback_requested = true;
                                        let saved_cfg = *reader_video_cfg
                                            .lock()
                                            .unwrap_or_else(|e| e.into_inner());
                                        let _ = internal_out_tx.send(
                                            NativeOutbound::VideoCodecConfig(
                                                VideoCodecConfigPayload {
                                                    mode: VideoCodecMode::Tiles,
                                                    lossless_text_refinement:
                                                        last_lossless_refinement,
                                                    hdr_tone_map: last_hdr_tone_map,
                                                    ..saved_cfg
                                                },
                                            ),
                                        );
                                    }
                                    continue;
                                }
                            },
                        };
                        // Zero-copy ping-pong buffer reuse: reclaim an unshared buffer from `spare_video_buf`
                        // (or `rgba_buf` itself if unshared) so 4K60 video avoids a 33.2 MB clone/frame!
                        let rgba_in: Vec<u8> = if let Some(spare) = spare_video_buf.take() {
                            Arc::try_unwrap(spare).unwrap_or_default()
                        } else {
                            Vec::new()
                        };
                        let reinit_this_frame = std::mem::take(&mut force_decoder_reinit);
                        let (decode_res, returned_buf, diag_opt, worker_died) = worker
                            .decode_frame(
                                vf.monitor_index,
                                vf.codec,
                                vf.width,
                                vf.height,
                                vf.data,
                                rgba_in,
                                reinit_this_frame,
                            )
                            .await;
                        if worker_died {
                            video_decoder_worker = None;
                            force_decoder_reinit = false;
                        }
                        if let Some(base) = diag_opt {
                            let base_changed =
                                last_decoder_base_diag.as_deref() != Some(base.as_str());
                            if base_changed {
                                let combined = match last_polish_delta.as_deref() {
                                    Some(d) => format!("{base} · {d}"),
                                    None => base.clone(),
                                };
                                last_decoder_base_diag = Some(base);
                                if reader_ev_tx
                                    .try_send(DirectNativeEvent::DecoderDiag(combined.clone()))
                                    .is_ok()
                                {
                                    last_decoder_emitted = Some(combined);
                                } else {
                                    last_decoder_emitted = None;
                                }
                            }
                        }
                        match decode_res {
                            Ok(Some(meta)) => {
                                let mut returned_buf = returned_buf;
                                // Reclaim excess capacity after resolution downscales (e.g. 4K -> 1080p).
                                if returned_buf.capacity() > returned_buf.len().saturating_mul(2) {
                                    returned_buf.shrink_to_fit();
                                }
                                let prev_buf =
                                    std::mem::replace(&mut rgba_buf, Arc::new(returned_buf));
                                spare_video_buf = Some(prev_buf);
                                consecutive_video_decode_errs = 0;
                                cur_w = meta.width;
                                cur_h = meta.height;
                                if let Some(v_luma) = sample_mean_luma_rgba(&rgba_buf, cur_w, cur_h)
                                {
                                    last_video_luma = Some((v_luma, Instant::now()));
                                }
                                frame_seq += 1;
                                win_frames = win_frames.saturating_add(1);
                                if let Ok(permit) = reader_ev_tx.try_reserve() {
                                    let frame = Arc::new(RgbaFrame {
                                        width: cur_w,
                                        height: cur_h,
                                        data: Arc::clone(&rgba_buf),
                                        seq: frame_seq,
                                    });
                                    permit.send(DirectNativeEvent::Frame(frame));
                                }
                            }
                            Ok(None) => {
                                if !returned_buf.is_empty() {
                                    spare_video_buf = Some(Arc::new(returned_buf));
                                }
                            }
                            Err(err) => {
                                if !returned_buf.is_empty() {
                                    spare_video_buf = Some(Arc::new(returned_buf));
                                }
                                consecutive_video_decode_errs =
                                    consecutive_video_decode_errs.saturating_add(1);
                                tracing::warn!(
                                    "Media Foundation video decode error (#{consecutive_video_decode_errs}): {err}"
                                );
                                if consecutive_video_decode_errs == 1 {
                                    awaiting_video_keyframe_until =
                                        Some(Instant::now() + Duration::from_millis(1500));
                                    let _ = internal_out_tx.send(NativeOutbound::RequestKeyframe);
                                } else if consecutive_video_decode_errs >= 5
                                    && !video_fallback_requested
                                {
                                    video_decoder_worker = None;
                                    spare_video_buf = None;
                                    awaiting_video_keyframe_until = None;
                                    last_decoder_base_diag = None;
                                    last_decoder_emitted = None;
                                    last_video_luma = None;
                                    last_polish_delta = None;
                                    // Step down HEVC -> H.264 AT MOST ONCE before abandoning hardware
                                    // video for Tiles (prevents infinite HEVC thread-thrash loops if
                                    // the host keeps streaming HEVC).
                                    if vf.codec == ActiveVideoCodec::Hevc
                                        && host_video_h264_supported
                                        && !hevc_stepdown_requested
                                    {
                                        hevc_stepdown_requested = true;
                                        consecutive_video_decode_errs = 0;
                                        ignore_hevc_until =
                                            Some(Instant::now() + Duration::from_millis(1500));
                                        tracing::warn!(
                                            "Persistent HEVC decode errors; stepping down to H.264"
                                        );
                                        let saved_cfg = *reader_video_cfg
                                            .lock()
                                            .unwrap_or_else(|e| e.into_inner());
                                        let _ = internal_out_tx.send(
                                            NativeOutbound::VideoCodecConfig(
                                                VideoCodecConfigPayload {
                                                    mode: VideoCodecMode::H264,
                                                    lossless_text_refinement:
                                                        last_lossless_refinement,
                                                    hdr_tone_map: last_hdr_tone_map,
                                                    ..saved_cfg
                                                },
                                            ),
                                        );
                                    } else {
                                        video_fallback_requested = true;
                                        ignore_hevc_until = None;
                                        tracing::warn!(
                                            "Persistent video decode errors; falling back to lossless LZ4/JPEG Tiles"
                                        );
                                        let saved_cfg = *reader_video_cfg
                                            .lock()
                                            .unwrap_or_else(|e| e.into_inner());
                                        let _ = internal_out_tx.send(
                                            NativeOutbound::VideoCodecConfig(
                                                VideoCodecConfigPayload {
                                                    mode: VideoCodecMode::Tiles,
                                                    lossless_text_refinement:
                                                        last_lossless_refinement,
                                                    hdr_tone_map: last_hdr_tone_map,
                                                    ..saved_cfg
                                                },
                                            ),
                                        );
                                    }
                                    let _ = internal_out_tx.send(NativeOutbound::RequestKeyframe);
                                }
                            }
                        }
                    }
                }
                NativeMessage::Pong(echo_us) => {
                    let now_us = conn_epoch.elapsed().as_micros() as u64;
                    if let Some(rtt) = consume_matching_pong_rtt(&reader_last_ping_us, echo_us, now_us) {
                        let had_rtt = last_rtt_ms.is_some();
                        last_rtt_ms = Some(rtt);
                        if !had_rtt {
                            force_telemetry_emit = true;
                        }
                    }
                }
                _ => {}
            }

            let elapsed = win_start.elapsed();
            if elapsed >= Duration::from_secs(1) || force_telemetry_emit {
                let secs = elapsed.as_secs_f64();
                let (fps, rx_bps, audio_bps) = if secs >= 1.0 {
                    last_fps = ((win_frames as f64 / secs) * 10.0).round() as f32 / 10.0;
                    last_rx_bps = (win_rx_bytes as f64 / secs).round() as u64;
                    last_audio_bps = (win_audio_bytes as f64 / secs).round() as u64;
                    has_completed_window = true;
                    win_start = Instant::now();
                    win_frames = 0;
                    win_rx_bytes = 0;
                    win_audio_bytes = 0;
                    (last_fps, last_rx_bps, last_audio_bps)
                } else if has_completed_window {
                    // Preserve the last completed 1s window during an early forced emit so live
                    // 60 FPS streams never glitch to 0.0 fps right after a window rollover.
                    (last_fps, last_rx_bps, last_audio_bps)
                } else {
                    let denom = secs.max(0.25);
                    let f = ((win_frames as f64 / denom) * 10.0).round() as f32 / 10.0;
                    let r = (win_rx_bytes as f64 / denom).round() as u64;
                    let a = (win_audio_bytes as f64 / denom).round() as u64;
                    (f, r, a)
                };
                let quic_stats = reader_quic_conn.as_ref().map(read_quic_connection_telemetry);
                let snap = SessionTelemetry {
                    // On QUIC prefer Quinn's transport-level smoothed RTT over application-layer
                    // Pong RTT, which can include decode/scheduling queueing delay.
                    rtt_ms: quic_stats.map(|s| s.rtt_ms).or(last_rtt_ms),
                    fps,
                    rx_bytes_per_sec: rx_bps,
                    audio_bytes_per_sec: audio_bps,
                    host_cpu_percent: last_host_tel.map(|t| t.cpu_percent),
                    host_ram_used_mb: last_host_tel.map(|t| t.ram_used_mb),
                    host_ram_total_mb: last_host_tel.map(|t| t.ram_total_mb),
                    host_ram_percent: last_host_tel.map(|t| t.ram_percent),
                    quic_lost_packets: quic_stats.map(|s| s.lost_packets),
                    quic_cwnd_bytes: quic_stats.map(|s| s.cwnd_bytes),
                };
                let _ = reader_ev_tx.try_send(DirectNativeEvent::Telemetry(snap));
            }
        }
    });

    tokio::pin!(writer_task);
    tokio::pin!(reader_task);

    let outcome = tokio::select! {
        res = &mut reader_task => {
            writer_task.abort();
            match res {
                Ok(inner) => inner,
                Err(_) => Ok(()),
            }
        }
        res = &mut writer_task => {
            // If the host initiated disconnect while the client was actively sending (e.g.
            // 60-125 Hz mouse input on QUIC), `writer_task` can observe peer teardown before
            // `reader_task` finishes draining `0x19 DisconnectNotice`. Allow a short drain window
            // unless client shutdown was already requested!
            if !is_watch_true_or_closed(&shutdown_rx)
                && let Ok(r_res) =
                    tokio::time::timeout(Duration::from_millis(250), &mut reader_task).await
            {
                match r_res {
                    Ok(inner) => inner,
                    Err(_) => Ok(()),
                }
            } else {
                reader_task.abort();
                match res {
                    Ok(inner) => inner,
                    Err(_) => Ok(()),
                }
            }
        }
        _ = wait_watch_true_or_closed(&mut shutdown_rx) => {
            // Abort reader immediately so stale audio/video frames can never race with reconnect(),
            // then allow writer_task to flush TLS close_notify / QUIC FIN cleanly before tearing down.
            reader_task.abort();
            let _ = tokio::time::timeout(Duration::from_millis(300), &mut writer_task).await;
            writer_task.abort();
            Ok(())
        }
    };

    if is_watch_true_or_closed(&shutdown_rx) {
        quic_ep_guard.close_and_drain(Duration::from_millis(100)).await;
    }

    outcome
}

/// Consumes a single-use monotonic ping timestamp and returns rounded RTT in milliseconds.
/// Rejects zero, mismatched, out-of-order, or replayed `Pong` packets.
fn consume_matching_pong_rtt(last_ping_us: &AtomicU64, echo_us: u64, now_us: u64) -> Option<u32> {
    if echo_us == 0 || now_us < echo_us {
        return None;
    }
    if last_ping_us
        .compare_exchange(echo_us, 0, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return None;
    }
    let delta_us = now_us - echo_us;
    Some((delta_us.saturating_add(500) / 1000).clamp(1, 60_000) as u32)
}

type VideoDecodeReply = (
    Result<Option<DecodedVideoFrameMeta>, String>,
    Vec<u8>,
    Option<String>,
);

enum VideoDecodeCommand {
    Decode {
        monitor_index: u32,
        codec: ActiveVideoCodec,
        width: u32,
        height: u32,
        annex_b: Vec<u8>,
        rgba_buf: Vec<u8>,
        force_reinit: bool,
        reply: oneshot::Sender<VideoDecodeReply>,
    },
    PruneMonitors {
        keep: Vec<u32>,
    },
}

struct MonitorDecoderSlot {
    decoder: MfVideoDecoder,
    dims: (u32, u32),
}

/// Dedicated OS thread owning bounded per-monitor Media Foundation `MfVideoDecoder` slots (capped
/// at [`MAX_SUBSCRIBED_MONITORS`] = 4) so COM/MF thread affinity is preserved, Tokio async workers
/// never block on video decoding, DPB memory stays isolated per display, and zero threads exist in
/// Tile mode or at idle. Dropping the sender terminates the worker thread cleanly without blocking.
struct VideoDecodeWorker {
    tx: mpsc::Sender<VideoDecodeCommand>,
}

impl VideoDecodeWorker {
    fn spawn() -> Result<Self, String> {
        let (tx, mut rx) = mpsc::channel::<VideoDecodeCommand>(4);
        std::thread::Builder::new()
            .name("versyxdesk-mf-video-dec".into())
            .spawn(move || {
                let mut slots: HashMap<u32, MonitorDecoderSlot> = HashMap::new();
                while let Some(cmd) = rx.blocking_recv() {
                    match cmd {
                        VideoDecodeCommand::PruneMonitors { keep } => {
                            slots.retain(|mon, _| keep.contains(mon));
                        }
                        VideoDecodeCommand::Decode {
                            monitor_index,
                            codec,
                            width,
                            height,
                            annex_b,
                            mut rgba_buf,
                            force_reinit,
                            reply,
                        } => {
                            if !slots.contains_key(&monitor_index)
                                && slots.len() >= MAX_SUBSCRIBED_MONITORS
                            {
                                let _ = reply.send((
                                    Err(format!(
                                        "Exceeded maximum concurrent video decoder slots ({MAX_SUBSCRIBED_MONITORS})"
                                    )),
                                    rgba_buf,
                                    None,
                                ));
                                continue;
                            }
                            let need_reinit = force_reinit
                                || match slots.get(&monitor_index) {
                                    Some(slot) => {
                                        slot.decoder.codec() != codec
                                            || slot.dims != (width, height)
                                    }
                                    None => true,
                                };
                            if need_reinit {
                                slots.remove(&monitor_index);
                                match MfVideoDecoder::new(codec, width, height) {
                                    Ok(d) => {
                                        slots.insert(
                                            monitor_index,
                                            MonitorDecoderSlot {
                                                decoder: d,
                                                dims: (width, height),
                                            },
                                        );
                                    }
                                    Err(err) => {
                                        let _ = reply.send((Err(err), rgba_buf, None));
                                        continue;
                                    }
                                }
                            }
                            let (res, diag) = if let Some(slot) = slots.get_mut(&monitor_index) {
                                let r = slot.decoder.decode_access_unit(
                                    &annex_b,
                                    width,
                                    height,
                                    &mut rgba_buf,
                                );
                                (r, slot.decoder.take_diag_if_changed())
                            } else {
                                (Err("Video decoder unavailable".into()), None)
                            };
                            if res.is_err() {
                                // Drop ONLY this monitor's broken MFT so sibling monitors stay live!
                                slots.remove(&monitor_index);
                            }
                            let _ = reply.send((res, rgba_buf, diag));
                        }
                    }
                }
            })
            .map_err(|e| format!("Failed spawning video decoder thread: {e}"))?;
        Ok(Self { tx })
    }

    async fn prune_monitors(&self, keep: Vec<u32>) {
        let _ = self.tx.send(VideoDecodeCommand::PruneMonitors { keep }).await;
    }

    #[allow(clippy::too_many_arguments)]
    async fn decode_frame(
        &self,
        monitor_index: u32,
        codec: ActiveVideoCodec,
        width: u32,
        height: u32,
        annex_b: Vec<u8>,
        rgba_buf: Vec<u8>,
        force_reinit: bool,
    ) -> (
        Result<Option<DecodedVideoFrameMeta>, String>,
        Vec<u8>,
        Option<String>,
        bool,
    ) {
        let (reply_tx, reply_rx) = oneshot::channel();
        let cmd = VideoDecodeCommand::Decode {
            monitor_index,
            codec,
            width,
            height,
            annex_b,
            rgba_buf,
            force_reinit,
            reply: reply_tx,
        };
        if let Err(err) = self.tx.send(cmd).await {
            let returned = match err.0 {
                VideoDecodeCommand::Decode { rgba_buf, .. } => rgba_buf,
                VideoDecodeCommand::PruneMonitors { .. } => Vec::new(),
            };
            return (
                Err("Video decoder worker channel closed".into()),
                returned,
                None,
                true,
            );
        }
        match reply_rx.await {
            Ok((res, buf, diag)) => (res, buf, diag, false),
            Err(_) => (
                Err("Video decoder worker exited unexpectedly".into()),
                Vec::new(),
                None,
                true,
            ),
        }
    }
}

/// Returns `true` only when a `NativeFrameUpdate` covers the entire framebuffer via contiguous
/// full-width lossless strips (`x == 0`, `y == covered_h`, `w == width`, non-JPEG), ensuring
/// partial updates or JPEG paused-screen placeholders never trigger bogus polish luma diffs.
fn is_full_screen_polish_update(update: &crate::desktop::native_proto::NativeFrameUpdate) -> bool {
    if update.width == 0 || update.height == 0 || update.tiles.is_empty() {
        return false;
    }
    let mut covered_h = 0u64;
    for t in &update.tiles {
        if t.x != 0
            || u64::from(t.y) != covered_h
            || t.w != update.width
            || t.h == 0
            || matches!(t.encoding, crate::desktop::native_proto::TileEncoding::Jpeg)
        {
            return false;
        }
        covered_h = covered_h.saturating_add(u64::from(t.h));
    }
    covered_h == u64::from(update.height)
}

#[cfg(test)]
mod tests {
    use super::{
        AudioSinkSlot, consume_matching_pong_rtt, normalize_audio_status_message,
        normalize_host_version,
    };
    use crate::desktop::audio::{AUDIO_CHANNELS, AUDIO_SAMPLE_RATE};
    use crate::desktop::native_proto::{AudioCodec, NativeAudioFrame};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};

    #[test]
    fn normalize_host_version_trims_sanitizes_and_bounds() {
        assert_eq!(normalize_host_version(""), None);
        assert_eq!(normalize_host_version("   \r\n\t  "), None);
        assert_eq!(normalize_host_version("\x1b\0\x07"), None);
        assert_eq!(normalize_host_version("\u{202E}\u{200F}\u{200B}🚀日本語"), None);
        assert_eq!(
            normalize_host_version("  0.1.5 \r\n"),
            Some("0.1.5".to_string())
        );
        assert_eq!(
            normalize_host_version("v0.1.5\0\x1b"),
            Some("v0.1.5".to_string())
        );
        // Unicode Cf/BiDi overrides (e.g. RLO U+202E) and non-ASCII/punctuation are stripped
        assert_eq!(
            normalize_host_version("\u{202E}v0.1.5+build_1-rc.2\u{202C} é 🚀 <>\""),
            Some("v0.1.5+build_1-rc.2".to_string())
        );

        let long = format!("0.1.5-{}", "a".repeat(64));
        let normalized = normalize_host_version(&long).expect("should keep bounded version");
        assert_eq!(normalized.chars().count(), 32);
        assert!(normalized.starts_with("0.1.5-"));
    }

    #[test]
    fn normalize_audio_status_message_strips_controls_bidi_and_truncates() {
        assert_eq!(normalize_audio_status_message(None), None);
        assert_eq!(normalize_audio_status_message(Some("   \r\n\t ".into())), None);
        assert_eq!(
            normalize_audio_status_message(Some("\u{202E}\u{2066}\x07\x1b".into())),
            None
        );
        assert_eq!(
            normalize_audio_status_message(Some("  No\x07 audio\u{202E} device\r\n ".into())),
            Some("No audio device".into())
        );
        let long = "a".repeat(240);
        let bounded = normalize_audio_status_message(Some(long)).expect("bounded message");
        assert_eq!(bounded.chars().count(), 160);
    }

    #[test]
    fn audio_sink_slot_conn_gate_blocks_stale_connection_frames() {
        let active_conn = Arc::new(AtomicU64::new(1));
        let root = AudioSinkSlot::new();
        let (tx, mut rx) = tokio::sync::mpsc::channel(4);
        let depth = Arc::new(std::sync::atomic::AtomicU32::new(65));
        root.attach_with_depth(tx, Some(depth));

        let conn1 = root.scoped(active_conn.clone(), 1);
        let conn2 = root.scoped(active_conn.clone(), 2);

        let make_frame = |seq| NativeAudioFrame {
            seq,
            timestamp_ms: seq * 20,
            sample_rate: AUDIO_SAMPLE_RATE,
            channels: AUDIO_CHANNELS,
            codec: AudioCodec::Opus,
            payload: vec![1, 2, 3],
        };

        assert_eq!(conn1.queued_latency_ms(), 65);
        conn1.try_push(make_frame(1));
        assert_eq!(rx.try_recv().unwrap().seq(), 1);

        // Advance active_conn to 2 (simulating reconnect): conn1 frames AND latency reads MUST be gated.
        active_conn.store(2, Ordering::SeqCst);
        assert_eq!(conn1.queued_latency_ms(), 0);
        assert_eq!(conn2.queued_latency_ms(), 65);
        conn1.try_push(make_frame(2));
        assert!(rx.try_recv().is_err());

        conn2.try_push(make_frame(3));
        assert_eq!(rx.try_recv().unwrap().seq(), 3);
    }

    #[test]
    fn pong_rtt_matching_is_single_use_and_rejects_spoofs_or_replays() {
        let slot = AtomicU64::new(0);
        // Zero / unsolicited pong rejected
        assert_eq!(consume_matching_pong_rtt(&slot, 0, 50_000), None);
        assert_eq!(consume_matching_pong_rtt(&slot, 10_000, 50_000), None);

        // Matching pong consumed once (12.4 ms -> 12 ms)
        slot.store(100_000, Ordering::Release);
        assert_eq!(consume_matching_pong_rtt(&slot, 100_000, 112_400), Some(12));
        // Replayed pong MUST be rejected so hostile peers cannot inflate RTT
        assert_eq!(consume_matching_pong_rtt(&slot, 100_000, 2_100_000), None);

        // Future/spoofed timestamp (now_us < echo_us) rejected without clearing pending slot
        slot.store(200_000, Ordering::Release);
        assert_eq!(consume_matching_pong_rtt(&slot, 200_000, 150_000), None);
        assert_eq!(consume_matching_pong_rtt(&slot, 999_999, 250_000), None);
        // Sub-millisecond loopback rounds cleanly to 1 ms
        assert_eq!(consume_matching_pong_rtt(&slot, 200_000, 200_200), Some(1));
    }

    #[test]
    fn is_full_screen_polish_update_rejects_partial_strips_and_accepts_full_coverage() {
        use crate::desktop::native_proto::{DirtyTile, NativeFrameUpdate, TileEncoding};
        let mk = |tiles: Vec<(u32, u32, u32, u32)>| NativeFrameUpdate {
            seq: 1,
            width: 1920,
            height: 1080,
            monitor_index: 0,
            moves: Vec::new(),
            tiles: tiles
                .into_iter()
                .map(|(x, y, w, h)| DirtyTile {
                    x,
                    y,
                    w,
                    h,
                    encoding: TileEncoding::Lz4Rgba,
                    payload: Vec::new(),
                })
                .collect(),
        };
        assert!(!super::is_full_screen_polish_update(&mk(vec![])));
        // Partial full-width strip (e.g. taskbar/status bar) must NOT trigger polish diff
        assert!(!super::is_full_screen_polish_update(&mk(vec![(0, 1040, 1920, 40)])));
        // Non-zero x partial rect must NOT trigger polish diff
        assert!(!super::is_full_screen_polish_update(&mk(vec![(64, 0, 1856, 1080)])));
        // Non-contiguous y gap or overlapping strips must NOT trigger polish diff
        assert!(!super::is_full_screen_polish_update(&mk(vec![
            (0, 0, 1920, 540),
            (0, 544, 1920, 540),
        ])));
        // JPEG paused-screen full-width strips must NOT trigger lossless polish diff
        let mut jpeg_full = mk(vec![(0, 0, 1920, 1080)]);
        jpeg_full.tiles[0].encoding = TileEncoding::Jpeg;
        assert!(!super::is_full_screen_polish_update(&jpeg_full));
        // Full-height strips covering all 1080 rows DO qualify
        assert!(super::is_full_screen_polish_update(&mk(vec![
            (0, 0, 1920, 256),
            (0, 256, 1920, 256),
            (0, 512, 1920, 256),
            (0, 768, 1920, 256),
            (0, 1024, 1920, 56),
        ])));
    }

    #[cfg(target_os = "windows")]
    #[tokio::test]
    async fn video_decode_worker_isolates_per_monitor_slots_caps_at_max_and_prunes_cleanly() {
        use super::{ActiveVideoCodec, MAX_SUBSCRIBED_MONITORS, VideoDecodeWorker};
        use crate::desktop::video_codec::probe_client_video_capabilities;

        if !probe_client_video_capabilities().h264_decoder {
            return;
        }
        let worker = VideoDecodeWorker::spawn().expect("spawn VideoDecodeWorker");
        // Empty valid-length dummy NAL (won't emit output yet, initializes decoder slot cleanly).
        let dummy_nal = vec![0u8, 0, 0, 1, 0x09, 0x10];
        for mon in 0..(MAX_SUBSCRIBED_MONITORS as u32) {
            let (res, _buf, _diag, died) = worker
                .decode_frame(
                    mon,
                    ActiveVideoCodec::H264,
                    320,
                    180,
                    dummy_nal.clone(),
                    Vec::new(),
                    false,
                )
                .await;
            assert!(!died, "worker must stay alive for slot {mon}");
            assert!(
                res.is_ok(),
                "slot {mon} should initialize cleanly within MAX_SUBSCRIBED_MONITORS (got {res:?})"
            );
        }

        // Adding a 5th concurrent monitor slot must fail cleanly without exceeding the cap.
        let (over_cap, _, _, died) = worker
            .decode_frame(
                MAX_SUBSCRIBED_MONITORS as u32,
                ActiveVideoCodec::H264,
                320,
                180,
                dummy_nal.clone(),
                Vec::new(),
                false,
            )
            .await;
        assert!(!died);
        assert!(
            over_cap.is_err(),
            "worker must enforce MAX_SUBSCRIBED_MONITORS cap"
        );

        // Pruning down to [0] frees slots 1..4 immediately so a new monitor index succeeds.
        worker.prune_monitors(vec![0]).await;
        let (after_prune, _, _, died) = worker
            .decode_frame(
                MAX_SUBSCRIBED_MONITORS as u32,
                ActiveVideoCodec::H264,
                320,
                180,
                dummy_nal,
                Vec::new(),
                false,
            )
            .await;
        assert!(!died);
        assert!(
            after_prune.is_ok(),
            "after prune_monitors([0]), a new monitor slot must succeed cleanly (got {after_prune:?})"
        );
    }

    #[tokio::test]
    async fn external_video_and_gamepad_sink_slots_respect_conn_gate_and_decode_tile_overlays() {
        use super::{
            CoalesceInputState, GamepadStatusSinkSlot, NativeOutbound, RawVideoFrame,
            RawVideoSinkSlot, TileOverlaySinkSlot, coalesce_native_outbound,
            decode_frame_update_to_tile_overlay,
        };
        use crate::desktop::native_proto::{
            ActiveVideoCodec, GamepadEventPayload, GamepadStatusKind, GamepadStatusPayload,
            NativeFrameUpdate, TouchEventPayload, TouchPhase, encode_dirty_tile_from_rgba,
        };

        let active_conn = Arc::new(AtomicU64::new(1));

        // 1. RawVideoSinkSlot connection-gated delivery
        let (vtx, mut vrx) = tokio::sync::mpsc::channel(4);
        let root_v = RawVideoSinkSlot::with_sender(vtx);
        let v1 = root_v.scoped(active_conn.clone(), 1);
        let v2 = root_v.scoped(active_conn.clone(), 2);
        let mk_raw = |seq| RawVideoFrame {
            monitor_index: 0,
            codec: ActiveVideoCodec::H264,
            width: 1920,
            height: 1080,
            seq,
            is_keyframe: seq == 1,
            bitrate_kbps: 2_000,
            annex_b: vec![0, 0, 0, 1, 0x67],
        };
        assert!(v1.send(mk_raw(1)).await);
        assert_eq!(vrx.try_recv().unwrap().seq, 1);
        active_conn.store(2, Ordering::SeqCst);
        assert!(!v1.send(mk_raw(2)).await);
        assert!(vrx.try_recv().is_err());
        assert!(v2.send(mk_raw(3)).await);
        assert_eq!(vrx.try_recv().unwrap().seq, 3);

        // 2. GamepadStatusSinkSlot connection-gated delivery
        let (gtx, mut grx) = tokio::sync::mpsc::channel(4);
        let root_g = GamepadStatusSinkSlot::with_sender(gtx);
        let g1 = root_g.scoped(active_conn.clone(), 1);
        let g2 = root_g.scoped(active_conn.clone(), 2);
        let rumble = GamepadStatusPayload {
            kind: GamepadStatusKind::Rumble,
            slot: Some(0),
            large_motor: 120,
            small_motor: 60,
            ..Default::default()
        };
        assert!(!g1.try_push(rumble.clone()));
        assert!(g2.try_push(rumble));
        assert_eq!(grx.try_recv().unwrap().large_motor, 120);

        // 3. decode_frame_update_to_tile_overlay (with move filtering/clamping) + TileOverlaySinkSlot
        let fb_w = 16u32;
        let fb_h = 8u32;
        let src = vec![0xAAu8; (fb_w * fb_h * 4) as usize];
        let tile = encode_dirty_tile_from_rgba(&src, fb_w, fb_h, 0, 0, fb_w, fb_h, 100)
            .expect("encode full lossless tile");
        let update = NativeFrameUpdate {
            seq: 9,
            width: fb_w,
            height: fb_h,
            monitor_index: 0,
            moves: vec![
                // Negative / OOB / zero / no-op moves must all be dropped
                crate::desktop::native_proto::MoveRect {
                    src_x: -1,
                    src_y: 0,
                    dst_x: 1,
                    dst_y: 0,
                    w: 4,
                    h: 4,
                },
                crate::desktop::native_proto::MoveRect {
                    src_x: 0,
                    src_y: 0,
                    dst_x: 16,
                    dst_y: 0,
                    w: 4,
                    h: 4,
                },
                crate::desktop::native_proto::MoveRect {
                    src_x: 2,
                    src_y: 2,
                    dst_x: 2,
                    dst_y: 2,
                    w: 4,
                    h: 4,
                },
                crate::desktop::native_proto::MoveRect {
                    src_x: 0,
                    src_y: 0,
                    dst_x: 4,
                    dst_y: 0,
                    w: 0,
                    h: 4,
                },
                // Valid move whose w/h overflows destination right/bottom edge must be clamped
                crate::desktop::native_proto::MoveRect {
                    src_x: 2,
                    src_y: 1,
                    dst_x: 10,
                    dst_y: 4,
                    w: 12,
                    h: 10,
                },
            ],
            tiles: vec![tile],
        };
        let overlay = decode_frame_update_to_tile_overlay(&update).expect("decode overlay");
        assert!(overlay.is_full_frame);
        assert_eq!(overlay.tiles.len(), 1);
        assert_eq!(overlay.tiles[0].rgba.len(), src.len());
        assert_eq!(
            overlay.moves,
            vec![crate::desktop::native_proto::MoveRect {
                src_x: 2,
                src_y: 1,
                dst_x: 10,
                dst_y: 4,
                w: 6, // min(12, 16-2=14, 16-10=6)
                h: 4, // min(10, 8-1=7, 8-4=4)
            }]
        );

        let (otx, mut orx) = tokio::sync::mpsc::channel(4);
        let root_o = TileOverlaySinkSlot::with_sender(otx);
        assert!(root_o.scoped(active_conn.clone(), 2).send(overlay).await);
        assert_eq!(orx.try_recv().unwrap().seq, 9);

        // 4. GamepadEvent coalescing merges pure analog updates while preserving button transitions
        let (out_tx, mut out_rx) = tokio::sync::mpsc::unbounded_channel();
        let g_a = GamepadEventPayload {
            slot: 0,
            connected: true,
            buttons: 0x1000,
            thumb_lx: 100,
            seq: 1,
            ..Default::default()
        };
        let g_b = GamepadEventPayload {
            thumb_lx: 500,
            seq: 2,
            ..g_a
        };
        let g_c = GamepadEventPayload {
            buttons: 0x3000, // button changed -> must NOT coalesce!
            thumb_lx: 700,
            seq: 3,
            ..g_a
        };
        out_tx.send(NativeOutbound::GamepadEvent(g_b)).unwrap();
        out_tx.send(NativeOutbound::GamepadEvent(g_c)).unwrap();
        let [first, second] = coalesce_native_outbound(
            NativeOutbound::GamepadEvent(g_a),
            &mut out_rx,
            CoalesceInputState::default(),
        );
        assert!(matches!(first, Some(NativeOutbound::GamepadEvent(g)) if g.seq == 2 && g.thumb_lx == 500));
        assert!(matches!(second, Some(NativeOutbound::GamepadEvent(g)) if g.seq == 3 && g.buttons == 0x3000));

        // Button-edge preservation: Mouse button-down at (100, 100) must NOT be overwritten by
        // subsequent drag at (110, 100) when prior mask was 0.
        out_tx
            .send(NativeOutbound::Mouse {
                x: 110,
                y: 100,
                button_mask: 1,
                wheel_delta_y: 0,
                wheel_delta_x: 0,
            })
            .unwrap();
        let [m1, m2] = coalesce_native_outbound(
            NativeOutbound::Mouse {
                x: 100,
                y: 100,
                button_mask: 1,
                wheel_delta_y: 0,
                wheel_delta_x: 0,
            },
            &mut out_rx,
            CoalesceInputState {
                last_abs_button_mask: 0,
                ..Default::default()
            },
        );
        assert!(matches!(m1, Some(NativeOutbound::Mouse { x: 100, button_mask: 1, .. })));
        assert!(m2.is_none());
        let _ = out_rx.try_recv();

        // Consecutive TouchEvent Move frames with matching contact IDs coalesce cleanly without
        // swallowing a trailing Up edge.
        let t1 = TouchEventPayload {
            monitor_index: 0,
            contacts: vec![crate::desktop::native_proto::TouchContact {
                contact_id: 1,
                phase: TouchPhase::Move,
                flags: 0x03,
                x: 10,
                y: 10,
                contact_width: 24,
                contact_height: 24,
                pressure: 512,
            }],
        };
        let mut t2 = t1.clone();
        t2.contacts[0].x = 40;
        let mut t3 = t1.clone();
        t3.contacts[0].phase = TouchPhase::Up;
        t3.contacts[0].x = 42;
        out_tx.send(NativeOutbound::TouchEvent(t2)).unwrap();
        out_tx.send(NativeOutbound::TouchEvent(t3)).unwrap();
        let [tf1, tf2] = coalesce_native_outbound(
            NativeOutbound::TouchEvent(t1),
            &mut out_rx,
            CoalesceInputState::default(),
        );
        assert!(matches!(tf1, Some(NativeOutbound::TouchEvent(ev)) if ev.contacts[0].x == 40 && ev.contacts[0].phase == TouchPhase::Move));
        assert!(matches!(tf2, Some(NativeOutbound::TouchEvent(ev)) if ev.contacts[0].x == 42 && ev.contacts[0].phase == TouchPhase::Up));
    }

    #[tokio::test]
    async fn connect_direct_native_with_options_routes_external_video_strips_legacy_abr_and_gates_mobile_inputs() {
        use super::{
            DirectNativeEvent, ExternalVideoConfig, GamepadStatusSinkSlot, NativeClientOptions,
            RawVideoSinkSlot, TileOverlaySinkSlot, connect_direct_native_with_options,
        };
        use crate::desktop::native_proto::{
            ActiveVideoCodec, AuthResultPayload, GamepadDriverState, GamepadEventPayload,
            GamepadStatusKind, GamepadStatusPayload, NativeFrameUpdate, NativeMessage,
            NativeVideoFrame, ServerHelloPayload, TouchContact, TouchEventPayload, TouchPhase,
            VideoCodecConfigPayload, VideoCodecMode, VideoCodecStatusPayload,
            build_server_tls_config, cert_sha256_bytes, compute_server_auth_hmac,
            encode_dirty_tile_from_rgba, load_or_generate_host_cert, read_native_message,
            read_native_message_with_limit, verify_client_auth_hmac, write_native_message,
        };
        use crate::types::{HostConfig, HostProtocol, NativeTransportMode};
        use std::time::Duration;
        use tokio::net::TcpListener;
        use tokio_rustls::TlsAcceptor;

        let tmp = std::env::temp_dir().join(format!(
            "versyxdesk-m25-direct-native-loopback-{}",
            uuid::Uuid::new_v4()
        ));
        let (cert_der, key_der, _fp) =
            load_or_generate_host_cert(&tmp).expect("generate loopback host cert");
        let cert_sha = cert_sha256_bytes(&cert_der);
        let tls_acceptor = TlsAcceptor::from(
            build_server_tls_config(cert_der, key_der).expect("build loopback server tls"),
        );
        let secret = "VXD-DEMO-M25-LOOPBACK";

        let make_host_cfg = |port: u16| HostConfig {
            id: "loopback-m25".into(),
            name: "Loopback Host".into(),
            description: None,
            protocol: HostProtocol::Native,
            hostname: "127.0.0.1".into(),
            port,
            username: None,
            password: Some(secret.into()),
            domain: None,
            security: None,
            ignore_cert: None,
            pinned_cert_sha256: None,
            mac_address: None,
            wol_broadcast: None,
            width: None,
            height: None,
            dpi: None,
            resize_method: None,
            monitor_preset: None,
            enable_wallpaper: None,
            enable_font_smoothing: None,
            enable_desktop_composition: None,
            enable_audio: Some(false),
            color_depth: None,
            saved_regions: None,
            guardrails: None,
            key_deck: None,
            ssh_tunnel: None,
            transport_mode: Some(NativeTransportMode::Tcp),
            rdp_monitor_layout: None,
            rdp_drive_redirection: None,
            rdp_shared_dir: None,
            rdp_drive_read_only: None,
            tags: None,
            created_at: String::new(),
            updated_at: String::new(),
        };

        // --- Case 1: External hardware video + active-video tile overlay + unsubscribed secondary
        //     0x44 filtering + legacy !mobile_abr_supported stripping + Rumble exclusive sink + 0x3F/0x3E ---
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind tcp");
        let port = listener.local_addr().unwrap().port();
        let acceptor1 = tls_acceptor.clone();
        let server_task = tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.expect("accept tcp");
            let mut tls = acceptor1.accept(tcp).await.expect("accept tls");
            let server_nonce = [0x42u8; 32];
            write_native_message(
                &mut tls,
                &NativeMessage::ServerHello(ServerHelloPayload {
                    version: 2,
                    host_name: String::new(),
                    nonce: server_nonce,
                    monitors: vec![],
                    active_monitor: 0,
                    width: 0,
                    height: 0,
                }),
            )
            .await
            .unwrap();

            let auth = match read_native_message_with_limit(&mut tls, 8192).await.unwrap() {
                NativeMessage::ClientAuth(a) => a,
                other => panic!("expected ClientAuth, got {other:?}"),
            };
            assert_eq!(auth.client_name, "VersyxDesk Mobile QA");
            assert!(auth.video_h264_capable);
            assert!(!auth.video_hevc_capable);
            assert!(!auth.multi_monitor_video_capable);
            assert!(auth.touch_input_capable);
            assert!(auth.gamepad_capable);
            assert!(auth.mobile_abr_capable);
            assert!(verify_client_auth_hmac(
                secret,
                &cert_sha,
                &server_nonce,
                &auth.client_nonce,
                &auth.hmac_sha256,
            ));

            let server_hmac =
                compute_server_auth_hmac(secret, &cert_sha, &server_nonce, &auth.client_nonce);
            write_native_message(
                &mut tls,
                &NativeMessage::AuthResult(AuthResultPayload {
                    ok: true,
                    message: "ok".into(),
                    server_hmac,
                    host_name: "Studio".into(),
                    width: 1280,
                    height: 720,
                    multi_monitor_supported: true,
                    video_h264_supported: true,
                    video_hevc_supported: true,
                    multi_monitor_video_supported: true,
                    touch_input_supported: true,
                    gamepad_supported: true,
                    gamepad_allowed: true,
                    gamepad_driver_available: true,
                    mobile_abr_supported: false, // legacy host: client MUST strip cellular ABR fields
                    ..Default::default()
                }),
            )
            .await
            .unwrap();

            // Verify auto-sent initial VideoCodecConfig stripped cellular ABR fields for legacy host
            let cfg_msg = loop {
                match tokio::time::timeout(Duration::from_secs(5), read_native_message(&mut tls))
                    .await
                    .expect("read initial VideoCodecConfig timeout")
                    .unwrap()
                {
                    NativeMessage::Ping(_) => continue,
                    other => break other,
                }
            };
            match cfg_msg {
                NativeMessage::VideoCodecConfig(cfg) => {
                    assert_eq!(cfg.mode, VideoCodecMode::H264);
                    assert_eq!(cfg.max_bitrate_kbps, 2_000);
                    assert_eq!(cfg.min_bitrate_kbps, 0);
                    assert_eq!(cfg.max_fps, 0);
                    assert_eq!(cfg.keyframe_interval_secs, 0);
                    assert!(!cfg.low_bandwidth_profile);
                }
                other => panic!("expected stripped VideoCodecConfig, got {other:?}"),
            }

            // Transition to active H.264 video mode
            write_native_message(
                &mut tls,
                &NativeMessage::VideoCodecStatus(VideoCodecStatusPayload {
                    active_codec: ActiveVideoCodec::H264,
                    hardware_accelerated: true,
                    h264_supported: true,
                    target_bitrate_kbps: 2_000,
                    ..Default::default()
                }),
            )
            .await
            .unwrap();

            // Send unsubscribed secondary monitor 0x44 frame FIRST (MUST be dropped by Blocker fix!)
            write_native_message(
                &mut tls,
                &NativeMessage::VideoFrame(NativeVideoFrame {
                    seq: 99,
                    monitor_index: 1,
                    width: 1280,
                    height: 720,
                    codec: ActiveVideoCodec::H264,
                    is_keyframe: true,
                    bitrate_kbps: 2_000,
                    data: vec![0, 0, 0, 1, 0x67, 0x99],
                }),
            )
            .await
            .unwrap();

            // Send primary monitor 0x44 frame (MUST reach raw_video_sink)
            write_native_message(
                &mut tls,
                &NativeMessage::VideoFrame(NativeVideoFrame {
                    seq: 42,
                    monitor_index: 0,
                    width: 1280,
                    height: 720,
                    codec: ActiveVideoCodec::H264,
                    is_keyframe: true,
                    bitrate_kbps: 2_000,
                    data: vec![0, 0, 0, 1, 0x65, 0x42],
                }),
            )
            .await
            .unwrap();

            // Send active-video lossless 0x10 FrameUpdate (MUST reach tile_overlay_sink, NOT ev_rx)
            let fb_rgba = vec![0xCCu8; 16 * 16 * 4];
            let tile = encode_dirty_tile_from_rgba(&fb_rgba, 16, 16, 0, 0, 8, 8, 100).unwrap();
            write_native_message(
                &mut tls,
                &NativeMessage::FrameUpdate(NativeFrameUpdate {
                    seq: 43,
                    width: 16,
                    height: 16,
                    monitor_index: 0,
                    moves: vec![],
                    tiles: vec![tile],
                }),
            )
            .await
            .unwrap();

            // Send Rumble (exclusive to gamepad_status_sink) then SlotState (both sink & ev_rx)
            write_native_message(
                &mut tls,
                &NativeMessage::GamepadStatus(GamepadStatusPayload {
                    kind: GamepadStatusKind::Rumble,
                    allowed: true,
                    driver_state: GamepadDriverState::Ready,
                    slot: Some(0),
                    connected: true,
                    active_slots_mask: 0x01,
                    large_motor: 210,
                    small_motor: 45,
                    ..Default::default()
                }),
            )
            .await
            .unwrap();
            write_native_message(
                &mut tls,
                &NativeMessage::GamepadStatus(GamepadStatusPayload {
                    kind: GamepadStatusKind::SlotState,
                    allowed: true,
                    driver_state: GamepadDriverState::Ready,
                    slot: Some(0),
                    connected: true,
                    active_slots_mask: 0x01,
                    ..Default::default()
                }),
            )
            .await
            .unwrap();

            // Expect validated TouchEvent (0x3F) and GamepadEvent (0x3E) from client
            let mut got_touch = false;
            let mut got_gamepad = false;
            while !(got_touch && got_gamepad) {
                match tokio::time::timeout(Duration::from_secs(5), read_native_message(&mut tls))
                    .await
                    .expect("read mobile input timeout")
                    .unwrap()
                {
                    NativeMessage::Ping(_) => continue,
                    NativeMessage::TouchEvent(te) => {
                        assert_eq!(te.monitor_index, 0);
                        assert_eq!(te.contacts.len(), 1);
                        assert_eq!(te.contacts[0].contact_id, 5);
                        got_touch = true;
                    }
                    NativeMessage::GamepadEvent(ge) => {
                        assert_eq!(ge.slot, 0);
                        assert!(ge.connected);
                        assert_eq!(ge.buttons, 0x1000);
                        got_gamepad = true;
                    }
                    other => panic!("unexpected client message {other:?}"),
                }
            }
        });

        let (raw_tx, mut raw_rx) = tokio::sync::mpsc::channel(4);
        let (tile_tx, mut tile_rx) = tokio::sync::mpsc::channel(4);
        let (gp_tx, mut gp_rx) = tokio::sync::mpsc::channel(4);
        let opts = NativeClientOptions {
            client_name: Some("VersyxDesk Mobile QA".into()),
            external_video: Some(ExternalVideoConfig {
                h264_capable: true,
                hevc_capable: false,
                multi_monitor_video_capable: false,
                raw_video_sink: RawVideoSinkSlot::with_sender(raw_tx),
                tile_overlay_sink: Some(TileOverlaySinkSlot::with_sender(tile_tx)),
                ordered_media_sink: None,
            }),
            gamepad_status_sink: Some(GamepadStatusSinkSlot::with_sender(gp_tx)),
            touch_input_capable: true,
            gamepad_capable: true,
            mobile_abr_capable: true,
            initial_video_config: Some(VideoCodecConfigPayload {
                mode: VideoCodecMode::H264,
                max_bitrate_kbps: 2_000,
                min_bitrate_kbps: 300,
                max_fps: 30,
                keyframe_interval_secs: 4,
                low_bandwidth_profile: true,
                ..Default::default()
            }),
        };

        let (handle, mut ev_rx) = connect_direct_native_with_options(
            make_host_cfg(port),
            false,
            None,
            None,
            None,
            None,
            opts,
        );

        let ready = tokio::time::timeout(Duration::from_secs(5), ev_rx.recv())
            .await
            .expect("ready timeout")
            .expect("ready event");
        match ready {
            DirectNativeEvent::Ready {
                video_h264_supported,
                video_hevc_supported,
                touch_input_supported,
                gamepad_supported,
                gamepad_allowed,
                gamepad_driver_available,
                mobile_abr_supported,
                ..
            } => {
                assert!(video_h264_supported);
                assert!(!video_hevc_supported);
                assert!(touch_input_supported);
                assert!(gamepad_supported);
                assert!(gamepad_allowed);
                assert!(gamepad_driver_available);
                assert!(!mobile_abr_supported);
            }
            other => panic!("expected Ready, got {other:?}"),
        }

        // Raw video frame must be primary monitor 0 (seq 42) — unsubscribed monitor 1 (seq 99) dropped!
        let raw_frame = tokio::time::timeout(Duration::from_secs(5), raw_rx.recv())
            .await
            .expect("raw video timeout")
            .expect("raw video frame");
        assert_eq!(raw_frame.monitor_index, 0);
        assert_eq!(raw_frame.seq, 42);
        assert_eq!(raw_frame.annex_b, vec![0, 0, 0, 1, 0x65, 0x42]);

        // Active-video FrameUpdate routed straight to tile_overlay_sink
        let overlay = tokio::time::timeout(Duration::from_secs(5), tile_rx.recv())
            .await
            .expect("tile overlay timeout")
            .expect("tile overlay");
        assert_eq!(overlay.seq, 43);
        assert_eq!(overlay.tiles.len(), 1);
        assert_eq!((overlay.tiles[0].width, overlay.tiles[0].height), (8, 8));

        // GamepadStatus sink receives Rumble first, then SlotState
        let gp1 = tokio::time::timeout(Duration::from_secs(5), gp_rx.recv())
            .await
            .expect("gp rumble timeout")
            .expect("gp rumble");
        assert_eq!(gp1.kind, GamepadStatusKind::Rumble);
        assert_eq!(gp1.large_motor, 210);
        let gp2 = tokio::time::timeout(Duration::from_secs(5), gp_rx.recv())
            .await
            .expect("gp slot timeout")
            .expect("gp slot");
        assert_eq!(gp2.kind, GamepadStatusKind::SlotState);

        // Drain ev_rx until SlotState arrives and assert neither Frame nor Rumble polluted ev_rx!
        loop {
            match tokio::time::timeout(Duration::from_secs(5), ev_rx.recv())
                .await
                .expect("ev_rx timeout")
                .expect("ev_rx item")
            {
                DirectNativeEvent::VideoCodecStatus(_) | DirectNativeEvent::Telemetry(_) => {}
                DirectNativeEvent::GamepadStatus(gs) => {
                    assert_eq!(
                        gs.kind,
                        GamepadStatusKind::SlotState,
                        "Rumble must bypass ev_rx when gamepad_status_sink is attached"
                    );
                    break;
                }
                DirectNativeEvent::Frame(_) => {
                    panic!("active-video FrameUpdate must route to tile_overlay_sink, not ev_rx")
                }
                other => panic!("unexpected ev_rx event {other:?}"),
            }
        }

        // Trigger a live network-change notification while the TCP TLS session is active and
        // confirm the pinned reader future keeps framing intact across subsequent inputs/messages.
        handle.notify_network_changed();
        handle
            .send_touch_event(TouchEventPayload {
                monitor_index: 0,
                contacts: vec![TouchContact {
                    contact_id: 5,
                    phase: TouchPhase::Down,
                    flags: 0x03,
                    x: 100,
                    y: 200,
                    contact_width: 12,
                    contact_height: 12,
                    pressure: 512,
                }],
            })
            .expect("send touch");
        handle
            .send_gamepad_event(GamepadEventPayload {
                slot: 0,
                connected: true,
                buttons: 0x1000,
                seq: 1,
                ..Default::default()
            })
            .expect("send gamepad");
        server_task.await.expect("mock server 1 finished cleanly");
        handle.close();
        let _ = handle.wait_closed_async(Duration::from_secs(2)).await;

        // --- Case 2: Legacy host (!touch_input_supported, !gamepad_supported) gates sends locally ---
        let listener2 = TcpListener::bind("127.0.0.1:0").await.expect("bind tcp 2");
        let port2 = listener2.local_addr().unwrap().port();
        let server_task2 = tokio::spawn(async move {
            let (tcp, _) = listener2.accept().await.unwrap();
            let mut tls = tls_acceptor.accept(tcp).await.unwrap();
            let server_nonce = [0x99u8; 32];
            write_native_message(
                &mut tls,
                &NativeMessage::ServerHello(ServerHelloPayload {
                    version: 2,
                    host_name: String::new(),
                    nonce: server_nonce,
                    monitors: vec![],
                    active_monitor: 0,
                    width: 0,
                    height: 0,
                }),
            )
            .await
            .unwrap();
            let auth = match read_native_message_with_limit(&mut tls, 8192).await.unwrap() {
                NativeMessage::ClientAuth(a) => a,
                other => panic!("expected ClientAuth, got {other:?}"),
            };
            let server_hmac =
                compute_server_auth_hmac(secret, &cert_sha, &server_nonce, &auth.client_nonce);
            write_native_message(
                &mut tls,
                &NativeMessage::AuthResult(AuthResultPayload {
                    ok: true,
                    message: "ok".into(),
                    server_hmac,
                    width: 1280,
                    height: 720,
                    touch_input_supported: false,
                    gamepad_supported: false,
                    ..Default::default()
                }),
            )
            .await
            .unwrap();
            // Keep socket open until client disconnects cleanly
            while read_native_message(&mut tls).await.is_ok() {}
        });

        let (handle2, mut ev_rx2) = connect_direct_native_with_options(
            make_host_cfg(port2),
            false,
            None,
            None,
            None,
            None,
            NativeClientOptions {
                touch_input_capable: true,
                gamepad_capable: true,
                ..Default::default()
            },
        );
        let ready2 = tokio::time::timeout(Duration::from_secs(5), ev_rx2.recv())
            .await
            .expect("ready2 timeout")
            .expect("ready2 event");
        assert!(matches!(
            ready2,
            DirectNativeEvent::Ready {
                touch_input_supported: false,
                gamepad_supported: false,
                ..
            }
        ));
        assert!(!handle2.touch_input_supported());
        assert!(!handle2.gamepad_supported());
        assert!(
            handle2
                .send_touch_event(TouchEventPayload {
                    monitor_index: 0,
                    contacts: vec![TouchContact {
                        contact_id: 1,
                        phase: TouchPhase::Down,
                        flags: 0x01,
                        x: 10,
                        y: 10,
                        contact_width: 4,
                        contact_height: 4,
                        pressure: 512,
                    }],
                })
                .is_err()
        );
        assert!(
            handle2
                .send_gamepad_event(GamepadEventPayload {
                    slot: 0,
                    connected: true,
                    ..Default::default()
                })
                .is_err()
        );
        handle2.close();
        let _ = handle2.wait_closed_async(Duration::from_secs(2)).await;
        let _ = server_task2.await;
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
