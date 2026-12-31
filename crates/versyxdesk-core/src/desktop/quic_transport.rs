use crate::desktop::audio::{AUDIO_SAMPLE_RATE, MAX_AUDIO_OPUS_PACKET_BYTES};
use crate::desktop::native_proto::{
    AudioCodec, FileTransferDirection, FileTransferPhase, MAX_NATIVE_AUDIO_PACKET_BYTES,
    NativeAudioFrame, NativeMessage, ShellEventPayload, build_client_tls_config_with_alpn,
    build_server_tls_config_with_alpn, cert_sha256_bytes,
};
use bytes::{BufMut, Bytes, BytesMut};
use quinn::crypto::rustls::{QuicClientConfig, QuicServerConfig};
use rustls::pki_types::{CertificateDer, ServerName};
use std::collections::HashSet;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::AsyncWriteExt;

pub use quinn::{Connection, ConnectionError, Endpoint, Incoming, RecvStream, SendStream, VarInt};

/// Dedicated ALPN identifier for Versyx Native v2 over QUIC (UDP + TLS 1.3).
/// Prevents cross-protocol confusion with HTTP/3 or other UDP/QUIC services.
pub const QUIC_ALPN: &[u8] = b"versyxdesk-v2";

/// Tailscale WireGuard virtual interface MTU is fixed at 1280 bytes (`net/tstun/mtu.go`).
/// Capping QUIC DPLPMTUD probes below the interface MTU prevents synchronous `WSAEMSGSIZE`
/// (WinSock 10040) errors every 10 minutes on Windows while still probing above 1200 bytes.
pub const QUIC_TAILSCALE_IPV4_MTU_UPPER_BOUND: u16 = 1252; // 1280 - 20 (IPv4) - 8 (UDP)
pub const QUIC_TAILSCALE_IPV6_MTU_UPPER_BOUND: u16 = 1232; // 1280 - 40 (IPv6) - 8 (UDP)
/// Conservative MTU cap safe for both IPv4 and IPv6 (including dual-stack IPv4-mapped IPv6)
/// connections traversing a 1280-MTU tunnel such as Tailscale.
pub const QUIC_TAILSCALE_SAFE_MTU_UPPER_BOUND: u16 = QUIC_TAILSCALE_IPV6_MTU_UPPER_BOUND;

/// Returns `true` if `ip` belongs to Tailscale's CGNAT IPv4 range (`100.64.0.0/10`, including
/// IPv4-mapped IPv6 `::ffff:100.64.0.0/106`) or Tailscale's IPv6 ULA prefix (`fd7a:115c:a1e0::/48`).
pub fn is_tailscale_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, _, _] = v4.octets();
            a == 100 && (b & 0xC0) == 64
        }
        IpAddr::V6(v6) => {
            if let Some(mapped) = v6.to_ipv4_mapped() {
                let [a, b, _, _] = mapped.octets();
                return a == 100 && (b & 0xC0) == 64;
            }
            let segs = v6.segments();
            segs[0] == 0xfd7a && segs[1] == 0x115c && segs[2] == 0xa1e0
        }
    }
}

/// Returns an appropriate QUIC DPLPMTUD `upper_bound` for `peer_ip` when it traverses a known
/// 1280-MTU overlay network (Tailscale), or `None` to keep Quinn's default 1452-byte discovery
/// for standard 1500-MTU LAN/WAN links.
pub fn quic_mtu_upper_bound_for_peer(peer_ip: IpAddr) -> Option<u16> {
    if !is_tailscale_ip(peer_ip) {
        return None;
    }
    match peer_ip {
        IpAddr::V4(_) => Some(QUIC_TAILSCALE_IPV4_MTU_UPPER_BOUND),
        IpAddr::V6(v6) if v6.to_ipv4_mapped().is_some() => Some(QUIC_TAILSCALE_IPV4_MTU_UPPER_BOUND),
        IpAddr::V6(_) => Some(QUIC_TAILSCALE_IPV6_MTU_UPPER_BOUND),
    }
}

/// Application error codes passed to `Connection::close(VarInt::from_u32(...), reason)`.
pub const QUIC_ERR_GRACEFUL_CLOSE: u32 = 0x00;
pub const QUIC_ERR_PREAUTH_VIOLATION: u32 = 0x01;
pub const QUIC_ERR_INVALID_LANE: u32 = 0x02;
pub const QUIC_ERR_DISALLOWED_MESSAGE: u32 = 0x03;
pub const QUIC_ERR_PROTOCOL_ERROR: u32 = 0x04;
pub const QUIC_ERR_AUTH_FAILED: u32 = 0x05;

/// Bounded per-connection QUIC stream, pre-auth DoS, and flow-control ceilings.
pub const QUIC_MAX_CONCURRENT_BIDI_STREAMS: u32 = 8;
pub const QUIC_MAX_CONCURRENT_UNI_STREAMS: u32 = 16;
pub const QUIC_IDLE_TIMEOUT: Duration = Duration::from_secs(30);
pub const QUIC_KEEPALIVE_INTERVAL: Duration = Duration::from_secs(5);
/// Small nonzero server datagram receive cap (required by `quinn-proto` for server `send_datagram`
/// to stay enabled, while bounding unsolicited client datagrams to 4 KiB per connection).
pub const QUIC_SERVER_DATAGRAM_RECV_BUF_BYTES: usize = 4 * 1024;
/// Client datagram receive cap (~16 KiB ≈ 80–120 Opus 20 ms frames) so bursts never bloat jitter.
pub const QUIC_CLIENT_DATAGRAM_RECV_BUF_BYTES: usize = 16 * 1024;
/// Tight datagram send queue (4 KiB ≈ 10–25 Opus 20 ms frames ≈ 200–500 ms max) so congestion
/// sheds stale audio immediately instead of queuing multi-second delayed playback.
pub const QUIC_DATAGRAM_SEND_BUF_BYTES: usize = 4 * 1024;
/// Target OS UDP socket receive/send buffer sizes (best-effort; kernel may clamp to rmem_max).
pub const QUIC_UDP_RECV_BUF_BYTES: usize = 2 * 1024 * 1024;
pub const QUIC_UDP_SEND_BUF_BYTES: usize = 1024 * 1024;
pub const QUIC_STREAM_RECV_WINDOW_BYTES: u32 = 4 * 1024 * 1024;
pub const QUIC_CONN_RECV_WINDOW_BYTES: u32 = 16 * 1024 * 1024;

/// Tight pre-auth handshake caps on the host QUIC server endpoint to prevent unauthenticated UDP
/// handshake memory amplification before per-IP rate limiting runs.
pub const QUIC_SERVER_MAX_INCOMING: usize = 64;
pub const QUIC_SERVER_INCOMING_BUFFER_BYTES: u64 = 64 * 1024;
pub const QUIC_SERVER_INCOMING_BUFFER_TOTAL_BYTES: u64 = 2 * 1024 * 1024;

/// 1-byte leading type tag for unreliable QUIC audio datagrams (matches `TAG_AUDIO_FRAME`).
pub const QUIC_DATAGRAM_TAG_AUDIO: u8 = 0x15;
const QUIC_AUDIO_DATAGRAM_HEADER_BYTES: usize = 15;

/// Independent QUIC stream lanes eliminating TCP head-of-line blocking across interactive input,
/// audio, 60 FPS video/tiles, interactive ConPTY shell I/O, and 2 GiB bulk file transfers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum QuicLaneId {
    /// Bidi stream #0 opened by client immediately after TLS 1.3 handshake.
    /// Carries pre-auth `ServerHello`/`ClientAuth`/`AuthPending`/`AuthResult`, keepalives,
    /// clipboard, telemetry, RPCs, and session control messages.
    Control = 0x01,
    /// Uni stream (client -> host) opened post-auth for ultra-low-latency mouse, keyboard, pen,
    /// pinch, and laser/annotation events.
    Input = 0x02,
    /// Uni stream (host -> client) opened post-auth for 60 FPS video frames & dirty-rect tiles.
    Media = 0x03,
    /// Uni stream (host -> client) opened lazily post-auth as reliable fallback for Opus audio
    /// when a packet exceeds `conn.max_datagram_size()` or peer datagrams are unavailable.
    Audio = 0x04,
    /// Bidi stream (client <-> host) opened post-auth for interactive ConPTY shell lifecycle & I/O
    /// (`ShellControl`/`ShellInput` client -> host, `ShellEvent(Opened/Exited/Error)`/`ShellOutput`
    /// host -> client) so terminal open -> output -> exit stay strictly FIFO-ordered.
    Shell = 0x05,
    /// Bidi stream (client <-> host) opened post-auth for lowest-priority bulk file transfers.
    Bulk = 0x06,
}

impl QuicLaneId {
    pub fn from_u8(v: u8) -> Option<Self> {
        match v {
            0x01 => Some(Self::Control),
            0x02 => Some(Self::Input),
            0x03 => Some(Self::Media),
            0x04 => Some(Self::Audio),
            0x05 => Some(Self::Shell),
            0x06 => Some(Self::Bulk),
            _ => None,
        }
    }

    /// Relative `quinn::SendStream::set_priority` weight (higher value = scheduled first).
    pub const fn priority(self) -> i32 {
        match self {
            Self::Control => 30,
            Self::Input => 25,
            Self::Audio => 20,
            Self::Media => 10,
            Self::Shell => 0,
            Self::Bulk => -10,
        }
    }
}

/// Writes the 1-byte lane identifier header onto a newly opened QUIC stream and configures its
/// scheduling priority.
pub async fn write_lane_header(send: &mut SendStream, lane: QuicLaneId) -> Result<(), String> {
    let _ = send.set_priority(lane.priority());
    send.write_all(&[lane as u8])
        .await
        .map_err(|e| format!("Failed writing QUIC lane header {lane:?}: {e}"))?;
    send.flush()
        .await
        .map_err(|e| format!("Failed flushing QUIC lane header {lane:?}: {e}"))
}

/// Reads and validates the 1-byte lane identifier header from an accepted QUIC stream.
///
/// **Caller contract:** Pre-auth and post-auth stream acceptors MUST wrap calls to
/// `read_lane_header` in a short bounded `tokio::time::timeout` (e.g. 5–10 s) so a silent peer
/// cannot pin a stream handler until the 30 s QUIC idle timeout fires.
pub async fn read_lane_header(recv: &mut RecvStream) -> Result<QuicLaneId, String> {
    let mut byte = [0u8; 1];
    recv.read_exact(&mut byte)
        .await
        .map_err(|e| format!("Failed reading QUIC lane header: {e}"))?;
    QuicLaneId::from_u8(byte[0])
        .ok_or_else(|| format!("Unknown QUIC stream lane header 0x{:02x}", byte[0]))
}

/// Exhaustive canonical outbound lane assignment for client-to-host messages over QUIC.
/// Returns `None` for host-to-client messages so invalid-direction sends fail closed at compile
/// and runtime if new protocol variants are added.
pub fn client_outbound_lane_for_message(msg: &NativeMessage) -> Option<QuicLaneId> {
    match msg {
        NativeMessage::ClientAuth(_)
        | NativeMessage::ClipboardSet(_)
        | NativeMessage::ClipboardImageSet(_)
        | NativeMessage::SelectMonitor(_)
        | NativeMessage::SubscribeMonitors(_)
        | NativeMessage::RequestKeyframe
        | NativeMessage::Ping(_)
        | NativeMessage::SetAudio(_)
        | NativeMessage::UiTreeRequest(_)
        | NativeMessage::HostUpdateRequest(_)
        | NativeMessage::FileListRequest(_)
        | NativeMessage::FileTransferBegin(_)
        | NativeMessage::FileTransferCancel(_)
        | NativeMessage::PowerActionRequest(_)
        | NativeMessage::DisplayModeRequest(_)
        | NativeMessage::PrivacyCurtainRequest(_)
        | NativeMessage::VideoCodecConfig(_)
        | NativeMessage::WindowControlRequest(_)
        | NativeMessage::SupportChatMessage(_)
        | NativeMessage::FileBrowserRequest(_) => Some(QuicLaneId::Control),

        NativeMessage::MouseEvent { .. }
        | NativeMessage::MonitorMouseEvent { .. }
        | NativeMessage::RelativeMouseEvent { .. }
        | NativeMessage::PenEvent(_)
        | NativeMessage::PinchGestureEvent(_)
        | NativeMessage::KeyEvent { .. }
        | NativeMessage::AnnotationEvent(_)
        | NativeMessage::TouchEvent(_)
        | NativeMessage::GamepadEvent(_) => Some(QuicLaneId::Input),

        NativeMessage::ShellControl(_) | NativeMessage::ShellInput(_) => Some(QuicLaneId::Shell),

        NativeMessage::FileUpload { .. } | NativeMessage::FileChunkUpload(_) => {
            Some(QuicLaneId::Bulk)
        }

        // Host-to-client messages are never valid client outbound traffic.
        NativeMessage::ServerHello(_)
        | NativeMessage::AuthPending(_)
        | NativeMessage::AuthResult(_)
        | NativeMessage::FrameUpdate(_)
        | NativeMessage::MonitorsChanged(_)
        | NativeMessage::ClipboardUpdate(_)
        | NativeMessage::FileTransferAck(_)
        | NativeMessage::Pong(_)
        | NativeMessage::AudioFrame(_)
        | NativeMessage::AudioStatus(_)
        | NativeMessage::ClipboardImageUpdate(_)
        | NativeMessage::HostTelemetry(_)
        | NativeMessage::DisconnectNotice(_)
        | NativeMessage::UiTreeResponse(_)
        | NativeMessage::HostUpdateStatus(_)
        | NativeMessage::CursorShapeUpdate(_)
        | NativeMessage::FileListResponse(_)
        | NativeMessage::FileChunkData(_)
        | NativeMessage::FileTransferEvent(_)
        | NativeMessage::PowerActionResult(_)
        | NativeMessage::DisplayModeResponse(_)
        | NativeMessage::PrivacyCurtainStatus(_)
        | NativeMessage::VideoFrame(_)
        | NativeMessage::VideoCodecStatus(_)
        | NativeMessage::WindowControlResponse(_)
        | NativeMessage::AnnotationStatus(_)
        | NativeMessage::SupportChatEvent(_)
        | NativeMessage::ShellOutput(_)
        | NativeMessage::ShellEvent(_)
        | NativeMessage::FileBrowserResponse(_)
        | NativeMessage::GamepadStatus(_) => None,
    }
}

/// Exhaustive canonical outbound lane assignment for host-to-client messages over QUIC.
/// Returns `None` for client-to-host messages.
///
/// FIFO ordering notes:
/// - `ShellEvent`: per-shell lifecycle events (`Opened`, `Exited`, `Error`) share the `Shell` bidi
///   lane with `ShellOutput` so trailing command output can never be overtaken by `Exited`;
///   unsolicited host policy toggles (`PolicyChanged`) ride `Control` so they reach the client
///   even before a `Shell` stream is opened.
/// - `FileTransferEvent`: `Download` `Accepted` and `Completed` share the `Bulk` bidi lane with
///   `FileChunkData` so `Accepted -> FileChunkData* (eof) -> Completed` is strictly FIFO and
///   `Completed` on higher-priority `Control` can never overtake queued chunks (nor can chunk 0
///   overtake `Accepted`). `Failed`, `Cancelled`, `Progress`, and all `Upload` `FileTransferEvent`
///   frames stay on `Control` for fast rejection/cancellation delivery.
pub fn host_outbound_lane_for_message(msg: &NativeMessage) -> Option<QuicLaneId> {
    match msg {
        NativeMessage::ServerHello(_)
        | NativeMessage::AuthPending(_)
        | NativeMessage::AuthResult(_)
        | NativeMessage::MonitorsChanged(_)
        | NativeMessage::ClipboardUpdate(_)
        | NativeMessage::ClipboardImageUpdate(_)
        | NativeMessage::FileTransferAck(_)
        | NativeMessage::Pong(_)
        | NativeMessage::AudioStatus(_)
        | NativeMessage::HostTelemetry(_)
        | NativeMessage::DisconnectNotice(_)
        | NativeMessage::UiTreeResponse(_)
        | NativeMessage::HostUpdateStatus(_)
        | NativeMessage::CursorShapeUpdate(_)
        | NativeMessage::FileListResponse(_)
        | NativeMessage::PowerActionResult(_)
        | NativeMessage::DisplayModeResponse(_)
        | NativeMessage::PrivacyCurtainStatus(_)
        | NativeMessage::VideoCodecStatus(_)
        | NativeMessage::WindowControlResponse(_)
        | NativeMessage::AnnotationStatus(_)
        | NativeMessage::SupportChatEvent(_)
        | NativeMessage::ShellEvent(ShellEventPayload::PolicyChanged { .. })
        | NativeMessage::FileBrowserResponse(_)
        | NativeMessage::GamepadStatus(_) => Some(QuicLaneId::Control),

        NativeMessage::FileTransferEvent(ev)
            if ev.direction == FileTransferDirection::Download
                && matches!(
                    ev.phase,
                    FileTransferPhase::Accepted | FileTransferPhase::Completed
                ) =>
        {
            Some(QuicLaneId::Bulk)
        }
        NativeMessage::FileTransferEvent(_) => Some(QuicLaneId::Control),

        NativeMessage::FrameUpdate(_) | NativeMessage::VideoFrame(_) => Some(QuicLaneId::Media),

        NativeMessage::AudioFrame(_) => Some(QuicLaneId::Audio),

        NativeMessage::ShellOutput(_)
        | NativeMessage::ShellEvent(
            ShellEventPayload::Opened { .. }
            | ShellEventPayload::Exited { .. }
            | ShellEventPayload::Error { .. },
        ) => Some(QuicLaneId::Shell),

        NativeMessage::FileChunkData(_) => Some(QuicLaneId::Bulk),

        // Client-to-host messages are never valid host outbound traffic.
        NativeMessage::ClientAuth(_)
        | NativeMessage::MouseEvent { .. }
        | NativeMessage::KeyEvent { .. }
        | NativeMessage::ClipboardSet(_)
        | NativeMessage::SelectMonitor(_)
        | NativeMessage::RequestKeyframe
        | NativeMessage::FileUpload { .. }
        | NativeMessage::Ping(_)
        | NativeMessage::SetAudio(_)
        | NativeMessage::ClipboardImageSet(_)
        | NativeMessage::UiTreeRequest(_)
        | NativeMessage::HostUpdateRequest(_)
        | NativeMessage::SubscribeMonitors(_)
        | NativeMessage::MonitorMouseEvent { .. }
        | NativeMessage::FileListRequest(_)
        | NativeMessage::FileTransferBegin(_)
        | NativeMessage::FileChunkUpload(_)
        | NativeMessage::FileTransferCancel(_)
        | NativeMessage::PowerActionRequest(_)
        | NativeMessage::DisplayModeRequest(_)
        | NativeMessage::PrivacyCurtainRequest(_)
        | NativeMessage::VideoCodecConfig(_)
        | NativeMessage::WindowControlRequest(_)
        | NativeMessage::RelativeMouseEvent { .. }
        | NativeMessage::PenEvent(_)
        | NativeMessage::PinchGestureEvent(_)
        | NativeMessage::AnnotationEvent(_)
        | NativeMessage::SupportChatMessage(_)
        | NativeMessage::ShellControl(_)
        | NativeMessage::ShellInput(_)
        | NativeMessage::FileBrowserRequest(_)
        | NativeMessage::TouchEvent(_)
        | NativeMessage::GamepadEvent(_) => None,
    }
}

/// Strict server-side allowlist validating that a decoded client-to-host message arrived on its
/// authorized QUIC lane. Rejects server->client tags and cross-lane smuggling.
pub fn is_allowed_on_client_to_host_lane(lane: QuicLaneId, msg: &NativeMessage) -> bool {
    client_outbound_lane_for_message(msg) == Some(lane)
}

/// Strict client-side allowlist validating that a decoded host-to-client message arrived on its
/// authorized QUIC lane. Rejects client->host tags and cross-lane smuggling.
pub fn is_allowed_on_host_to_client_lane(lane: QuicLaneId, msg: &NativeMessage) -> bool {
    host_outbound_lane_for_message(msg) == Some(lane)
}

/// Encodes a validated `NativeAudioFrame` into a compact unreliable QUIC datagram (`15 + payload` B).
pub fn encode_audio_datagram(af: &NativeAudioFrame) -> Result<Bytes, String> {
    if af.sample_rate != AUDIO_SAMPLE_RATE {
        return Err(format!(
            "Unsupported QUIC audio sample rate: {}",
            af.sample_rate
        ));
    }
    if af.channels == 0 || af.channels > 2 {
        return Err(format!("Unsupported QUIC audio channels: {}", af.channels));
    }
    let max_codec_bytes = match af.codec {
        AudioCodec::Opus => MAX_NATIVE_AUDIO_PACKET_BYTES.min(MAX_AUDIO_OPUS_PACKET_BYTES),
    };
    if af.payload.is_empty() || af.payload.len() > max_codec_bytes {
        return Err(format!(
            "Invalid QUIC audio datagram payload size: {} bytes",
            af.payload.len()
        ));
    }
    let mut buf = BytesMut::with_capacity(QUIC_AUDIO_DATAGRAM_HEADER_BYTES + af.payload.len());
    buf.put_u8(QUIC_DATAGRAM_TAG_AUDIO);
    buf.put_u32(af.seq);
    buf.put_u32(af.timestamp_ms);
    buf.put_u32(af.sample_rate);
    buf.put_u8(af.channels);
    buf.put_u8(af.codec as u8);
    buf.put_slice(&af.payload);
    Ok(buf.freeze())
}

/// Decodes and validates an inbound unreliable QUIC datagram into a `NativeAudioFrame`.
pub fn decode_audio_datagram(raw: &[u8]) -> Result<NativeAudioFrame, String> {
    if raw.len() <= QUIC_AUDIO_DATAGRAM_HEADER_BYTES {
        return Err("Truncated QUIC audio datagram".into());
    }
    if raw[0] != QUIC_DATAGRAM_TAG_AUDIO {
        return Err(format!("Unexpected QUIC datagram tag 0x{:02x}", raw[0]));
    }
    let seq = u32::from_be_bytes([raw[1], raw[2], raw[3], raw[4]]);
    let timestamp_ms = u32::from_be_bytes([raw[5], raw[6], raw[7], raw[8]]);
    let sample_rate = u32::from_be_bytes([raw[9], raw[10], raw[11], raw[12]]);
    let channels = raw[13];
    let codec = AudioCodec::from_u8(raw[14])
        .ok_or_else(|| format!("Unknown QUIC audio codec id {}", raw[14]))?;
    let payload = &raw[QUIC_AUDIO_DATAGRAM_HEADER_BYTES..];

    if sample_rate != AUDIO_SAMPLE_RATE {
        return Err(format!("Unsupported QUIC audio sample rate: {sample_rate}"));
    }
    if channels == 0 || channels > 2 {
        return Err(format!("Unsupported QUIC audio channels: {channels}"));
    }
    let max_codec_bytes = match codec {
        AudioCodec::Opus => MAX_NATIVE_AUDIO_PACKET_BYTES.min(MAX_AUDIO_OPUS_PACKET_BYTES),
    };
    if payload.is_empty() || payload.len() > max_codec_bytes {
        return Err(format!(
            "Invalid QUIC audio datagram payload size: {} bytes",
            payload.len()
        ));
    }
    Ok(NativeAudioFrame {
        seq,
        timestamp_ms,
        sample_rate,
        channels,
        codec,
        payload: payload.to_vec(),
    })
}

/// Outcome of attempting to transmit a `NativeAudioFrame` as an unreliable QUIC datagram.
#[derive(Debug, PartialEq, Eq)]
pub enum AudioDatagramSendResult {
    Sent,
    FallbackToStream,
    Error(String),
}

/// Attempts to transmit an Opus audio frame as a zero-HOL-blocking unreliable QUIC datagram.
/// Returns `FallbackToStream` whenever peer datagrams are unavailable or the packet exceeds the
/// path's live `max_datagram_size()`.
pub fn try_send_audio_datagram(
    conn: &Connection,
    frame: &NativeAudioFrame,
) -> AudioDatagramSendResult {
    let encoded = match encode_audio_datagram(frame) {
        Ok(b) => b,
        Err(err) => return AudioDatagramSendResult::Error(err),
    };
    let Some(max_dgram) = conn.max_datagram_size() else {
        return AudioDatagramSendResult::FallbackToStream;
    };
    if encoded.len() > max_dgram {
        return AudioDatagramSendResult::FallbackToStream;
    }
    match conn.send_datagram(encoded) {
        Ok(()) => AudioDatagramSendResult::Sent,
        Err(quinn::SendDatagramError::TooLarge)
        | Err(quinn::SendDatagramError::UnsupportedByPeer)
        | Err(quinn::SendDatagramError::Disabled) => AudioDatagramSendResult::FallbackToStream,
        Err(quinn::SendDatagramError::ConnectionLost(err)) => {
            AudioDatagramSendResult::Error(format!("QUIC connection lost: {err}"))
        }
    }
}

/// Builds a bounded `quinn::TransportConfig` tuned for host (`is_server = true`, tiny datagram
/// receive buffer) or client (`is_server = false`, audio burst receive headroom).
pub fn build_quic_transport_config(is_server: bool) -> Result<Arc<quinn::TransportConfig>, String> {
    build_quic_transport_config_with_mtu_cap(is_server, None)
}

/// Builds a bounded `quinn::TransportConfig` with an optional DPLPMTUD `upper_bound` cap (used
/// for 1280-MTU overlay networks such as Tailscale so Windows never hits `WSAEMSGSIZE` probes).
pub fn build_quic_transport_config_with_mtu_cap(
    is_server: bool,
    mtu_upper_bound: Option<u16>,
) -> Result<Arc<quinn::TransportConfig>, String> {
    let mut cfg = quinn::TransportConfig::default();
    let idle: quinn::IdleTimeout = QUIC_IDLE_TIMEOUT
        .try_into()
        .map_err(|e| format!("Invalid QUIC idle timeout: {e}"))?;
    cfg.max_idle_timeout(Some(idle));
    cfg.keep_alive_interval(Some(QUIC_KEEPALIVE_INTERVAL));
    let recv_dgram_cap = if is_server {
        QUIC_SERVER_DATAGRAM_RECV_BUF_BYTES
    } else {
        QUIC_CLIENT_DATAGRAM_RECV_BUF_BYTES
    };
    cfg.datagram_receive_buffer_size(Some(recv_dgram_cap));
    cfg.datagram_send_buffer_size(QUIC_DATAGRAM_SEND_BUF_BYTES);
    cfg.max_concurrent_bidi_streams(VarInt::from_u32(QUIC_MAX_CONCURRENT_BIDI_STREAMS));
    cfg.max_concurrent_uni_streams(VarInt::from_u32(QUIC_MAX_CONCURRENT_UNI_STREAMS));
    cfg.stream_receive_window(VarInt::from_u32(QUIC_STREAM_RECV_WINDOW_BYTES));
    cfg.receive_window(VarInt::from_u32(QUIC_CONN_RECV_WINDOW_BYTES));
    cfg.send_window(u64::from(QUIC_CONN_RECV_WINDOW_BYTES));
    // BBR congestion control prevents bufferbloat queues on Wi-Fi / 4G / 5G / Tailscale links
    // while sustaining full 60 FPS video throughput without CUBIC's loss-driven sawtooth stalls.
    cfg.congestion_controller_factory(Arc::new(quinn::congestion::BbrConfig::default()));
    if let Some(upper_bound) = mtu_upper_bound {
        let mut mtu_cfg = quinn::MtuDiscoveryConfig::default();
        mtu_cfg.upper_bound(upper_bound.max(1200));
        cfg.mtu_discovery_config(Some(mtu_cfg));
    }
    Ok(Arc::new(cfg))
}

/// Builds a strict TLS 1.3 `quinn::ServerConfig` with ALPN `versyxdesk-v2`, zero 0-RTT early data,
/// zero TLS 1.3 session tickets, tight pre-auth DoS buffers, and VersyxDesk's bounded transport
/// parameters.
pub fn build_quic_server_config(
    cert_der: Vec<u8>,
    key_der: Vec<u8>,
) -> Result<quinn::ServerConfig, String> {
    build_quic_server_config_with_mtu_cap(cert_der, key_der, None)
}

/// Builds a strict TLS 1.3 `quinn::ServerConfig` with an optional DPLPMTUD `upper_bound` cap
/// (for per-peer acceptance over 1280-MTU tunnels via `Incoming::accept_with`).
pub fn build_quic_server_config_with_mtu_cap(
    cert_der: Vec<u8>,
    key_der: Vec<u8>,
    mtu_upper_bound: Option<u16>,
) -> Result<quinn::ServerConfig, String> {
    crate::ensure_rustls_crypto_provider();
    let tls_cfg = build_server_tls_config_with_alpn(cert_der, key_der, &[QUIC_ALPN])?;
    let crypto = QuicServerConfig::try_from(tls_cfg)
        .map_err(|e| format!("Failed creating QUIC server crypto config: {e}"))?;
    let mut server_cfg = quinn::ServerConfig::with_crypto(Arc::new(crypto));
    server_cfg.transport_config(build_quic_transport_config_with_mtu_cap(true, mtu_upper_bound)?);
    server_cfg.max_incoming(QUIC_SERVER_MAX_INCOMING);
    server_cfg.incoming_buffer_size(QUIC_SERVER_INCOMING_BUFFER_BYTES);
    server_cfg.incoming_buffer_size_total(QUIC_SERVER_INCOMING_BUFFER_TOTAL_BYTES);
    Ok(server_cfg)
}

/// Builds a strict TLS 1.3 `quinn::ClientConfig` with ALPN `versyxdesk-v2`, zero 0-RTT early data,
/// disabled session resumption, and our self-signed verifier (authenticity enforced via
/// channel-bound mutual HMAC-SHA256 tied to the exact leaf certificate SHA-256).
pub fn build_quic_client_config() -> Result<quinn::ClientConfig, String> {
    build_quic_client_config_with_mtu_cap(None)
}

/// Builds a strict TLS 1.3 `quinn::ClientConfig` with an optional DPLPMTUD `upper_bound` cap.
pub fn build_quic_client_config_with_mtu_cap(
    mtu_upper_bound: Option<u16>,
) -> Result<quinn::ClientConfig, String> {
    crate::ensure_rustls_crypto_provider();
    let tls_cfg = build_client_tls_config_with_alpn(&[QUIC_ALPN]);
    let crypto = QuicClientConfig::try_from(tls_cfg)
        .map_err(|e| format!("Failed creating QUIC client crypto config: {e}"))?;
    let mut client_cfg = quinn::ClientConfig::new(Arc::new(crypto));
    client_cfg.transport_config(build_quic_transport_config_with_mtu_cap(
        false,
        mtu_upper_bound,
    )?);
    Ok(client_cfg)
}

/// Binds a non-blocking UDP socket with tuned 2 MiB recv / 1 MiB send kernel buffers (best-effort)
/// so 60 FPS bursty video IDRs over Wi-Fi / 5G / Tailscale avoid OS socket drop stalls.
fn bind_tuned_udp_socket(bind_addr: SocketAddr) -> Result<std::net::UdpSocket, String> {
    let domain = match bind_addr {
        SocketAddr::V4(_) => socket2::Domain::IPV4,
        SocketAddr::V6(_) => socket2::Domain::IPV6,
    };
    let sock = socket2::Socket::new(domain, socket2::Type::DGRAM, Some(socket2::Protocol::UDP))
        .map_err(|e| format!("Failed creating UDP socket for {bind_addr}: {e}"))?;
    let _ = sock.set_recv_buffer_size(QUIC_UDP_RECV_BUF_BYTES);
    let _ = sock.set_send_buffer_size(QUIC_UDP_SEND_BUF_BYTES);
    sock.set_nonblocking(true)
        .map_err(|e| format!("Failed setting UDP socket nonblocking for {bind_addr}: {e}"))?;
    sock.bind(&bind_addr.into())
        .map_err(|e| format!("Failed binding QUIC UDP socket on {bind_addr}: {e}"))?;
    Ok(sock.into())
}

/// Binds a `quinn::Endpoint` server on `bind_addr` (UDP) using the host's persistent ECDSA leaf
/// certificate and private key with tuned kernel UDP buffers.
pub fn bind_quic_server_endpoint(
    bind_addr: SocketAddr,
    cert_der: Vec<u8>,
    key_der: Vec<u8>,
) -> Result<Endpoint, String> {
    let server_cfg = build_quic_server_config(cert_der, key_der)?;
    let udp = bind_tuned_udp_socket(bind_addr)?;
    Endpoint::new(
        quinn::EndpointConfig::default(),
        Some(server_cfg),
        udp,
        Arc::new(quinn::TokioRuntime),
    )
    .map_err(|e| format!("Failed creating QUIC UDP endpoint on {bind_addr}: {e}"))
}

/// Rebinds a live client `quinn::Endpoint` onto a freshly bound local UDP socket (triggering RFC
/// 9000 active connection migration across Wi-Fi ↔ 5G interface transitions without waiting for the
/// 30 s idle timeout).
pub fn rebind_quic_client_endpoint(endpoint: &Endpoint, peer_ip: IpAddr) -> Result<(), String> {
    let local_bind = match peer_ip {
        IpAddr::V4(_) => SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0),
        IpAddr::V6(_) => SocketAddr::new(IpAddr::V6(Ipv6Addr::UNSPECIFIED), 0),
    };
    let udp = bind_tuned_udp_socket(local_bind)?;
    endpoint
        .rebind(udp)
        .map_err(|e| format!("Failed rebinding QUIC client UDP socket ({local_bind}): {e}"))
}

/// Extracts the exact peer leaf TLS certificate SHA-256 digest from an established QUIC connection
/// for pre-auth pinning (`pinned_cert_sha256`) and channel-bound `VDXP-AUTH-V2` mutual HMAC.
pub fn extract_quic_peer_cert_sha256(conn: &Connection) -> Result<[u8; 32], String> {
    let identity = conn
        .peer_identity()
        .ok_or_else(|| "VersyxDesk Native QUIC host presented no TLS certificate".to_string())?;
    let certs = identity
        .downcast::<Vec<CertificateDer<'static>>>()
        .map_err(|_| "Unexpected QUIC peer certificate identity type".to_string())?;
    let leaf = certs
        .first()
        .ok_or_else(|| {
            "VersyxDesk Native QUIC host presented an empty certificate chain".to_string()
        })?;
    Ok(cert_sha256_bytes(leaf.as_ref()))
}

/// Live QUIC path telemetry snapshot surfaced in `SessionTelemetry` and host ABR.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct QuicConnectionTelemetry {
    pub rtt_ms: u32,
    pub lost_packets: u64,
    pub cwnd_bytes: u64,
    pub congestion_events: u64,
}

pub fn read_quic_connection_telemetry(conn: &Connection) -> QuicConnectionTelemetry {
    let stats = conn.stats();
    let rtt_ms = conn.rtt().as_millis().clamp(1, 60_000) as u32;
    QuicConnectionTelemetry {
        rtt_ms,
        lost_packets: stats.path.lost_packets,
        cwnd_bytes: stats.path.cwnd,
        congestion_events: stats.path.congestion_events,
    }
}

/// RAII cancellation guard ensuring an ephemeral client `quinn::Endpoint` is immediately closed
/// if `connect_quic_peer` is cancelled mid-handshake (e.g. during `Auto` staggered TCP race).
struct QuicEndpointCancelGuard {
    endpoint: Option<Endpoint>,
}

impl QuicEndpointCancelGuard {
    fn new(endpoint: Endpoint) -> Self {
        Self {
            endpoint: Some(endpoint),
        }
    }

    fn as_ref(&self) -> Option<&Endpoint> {
        self.endpoint.as_ref()
    }

    fn take(mut self) -> Endpoint {
        self.endpoint
            .take()
            .expect("QuicEndpointCancelGuard::take called once")
    }
}

impl Drop for QuicEndpointCancelGuard {
    fn drop(&mut self) {
        if let Some(ep) = self.endpoint.take() {
            ep.close(VarInt::from_u32(QUIC_ERR_GRACEFUL_CLOSE), b"cancelled");
        }
    }
}

/// Resolves `hostname:port` and establishes a QUIC (UDP + TLS 1.3) connection under a single
/// overall `timeout` deadline across DNS lookup and per-address handshake attempts.
/// Returns both the ephemeral client `Endpoint` (caller keeps alive for the connection lifetime
/// and closes on teardown) and the established `Connection`.
pub async fn connect_quic_peer(
    hostname: &str,
    port: u16,
    timeout: Duration,
) -> Result<(Endpoint, Connection), String> {
    let clean_host = hostname
        .trim()
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(hostname.trim());
    if clean_host.is_empty() {
        return Err("Host address is empty".into());
    }
    if port == 0 {
        return Err("Host port must be non-zero".into());
    }

    let deadline = tokio::time::Instant::now() + timeout;
    let raw_addrs: Vec<SocketAddr> = if let Ok(ip) = clean_host.parse::<IpAddr>() {
        vec![SocketAddr::new(ip, port)]
    } else {
        tokio::time::timeout_at(deadline, tokio::net::lookup_host((clean_host, port)))
            .await
            .map_err(|_| format!("DNS lookup timed out for {clean_host}:{port}"))?
            .map_err(|e| format!("DNS lookup failed for {clean_host}:{port}: {e}"))?
            .collect()
    };

    // Deduplicate resolved socket addresses while preferring IPv4 first on dual-stack hosts.
    let mut seen: HashSet<SocketAddr> = HashSet::with_capacity(raw_addrs.len());
    let mut ordered_addrs: Vec<SocketAddr> = raw_addrs
        .into_iter()
        .filter(|addr| seen.insert(*addr))
        .collect();
    if ordered_addrs.is_empty() {
        return Err(format!("No socket addresses resolved for {clean_host}:{port}"));
    }
    ordered_addrs.sort_by_key(|a| u8::from(a.is_ipv6()));

    let sni = if ServerName::try_from(clean_host.to_string()).is_ok() {
        clean_host.to_string()
    } else {
        "versyxdesk.local".to_string()
    };
    let default_client_cfg = build_quic_client_config()?;
    let total_addrs = ordered_addrs.len();
    let mut last_err = String::from("QUIC connection failed");

    for (idx, addr) in ordered_addrs.into_iter().enumerate() {
        let now = tokio::time::Instant::now();
        let remaining = deadline.saturating_duration_since(now);
        if remaining.is_zero() {
            return Err(format!("QUIC handshake timed out with {clean_host}:{port}"));
        }
        // Fairly slice remaining time across fallback addresses so one UDP-blackholed IP cannot
        // starve subsequent resolved addresses on dual-stack hosts.
        let addrs_left = (total_addrs - idx) as u32;
        let per_addr_budget = if addrs_left <= 1 {
            remaining
        } else {
            let floor = Duration::from_millis(500).min(remaining / 2);
            (remaining / addrs_left).max(floor).min(remaining)
        };
        let attempt_deadline = now + per_addr_budget;

        let local_bind = match addr.ip() {
            IpAddr::V4(_) => SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0),
            IpAddr::V6(_) => SocketAddr::new(IpAddr::V6(Ipv6Addr::UNSPECIFIED), 0),
        };
        let udp = match bind_tuned_udp_socket(local_bind) {
            Ok(sock) => sock,
            Err(err) => {
                last_err = err;
                continue;
            }
        };
        let mut endpoint = match Endpoint::new(
            quinn::EndpointConfig::default(),
            None,
            udp,
            Arc::new(quinn::TokioRuntime),
        ) {
            Ok(ep) => ep,
            Err(err) => {
                last_err = format!("Failed creating local QUIC UDP endpoint ({local_bind}): {err}");
                continue;
            }
        };
        let addr_client_cfg = match quic_mtu_upper_bound_for_peer(addr.ip()) {
            Some(cap) => build_quic_client_config_with_mtu_cap(Some(cap))?,
            None => default_client_cfg.clone(),
        };
        endpoint.set_default_client_config(addr_client_cfg);
        let ep_guard = QuicEndpointCancelGuard::new(endpoint);
        let connecting = match ep_guard.as_ref().expect("endpoint present").connect(addr, &sni) {
            Ok(c) => c,
            Err(err) => {
                last_err = format!("QUIC connect setup failed for {addr}: {err}");
                continue;
            }
        };
        match tokio::time::timeout_at(attempt_deadline, connecting).await {
            Ok(Ok(conn)) => return Ok((ep_guard.take(), conn)),
            Ok(Err(err)) => {
                last_err = format!("QUIC handshake failed with {addr}: {err}");
            }
            Err(_) => {
                last_err = format!("QUIC handshake timed out with {addr}");
            }
        }
    }

    Err(last_err)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::native_proto::{
        AuthResultPayload, ClientAuthPayload, FileChunkPayload, FileTransferBeginPayload,
        FileTransferDirection, GamepadEventPayload, GamepadStatusPayload, NativeFrameUpdate,
        NativePenEvent, NativePinchGestureEvent, PenPhase, PinchPhase, ServerHelloPayload,
        ShellControlPayload, ShellIoPayload, TouchContact, TouchEventPayload, TouchPhase,
        compute_client_auth_hmac, compute_server_auth_hmac, load_or_generate_host_cert,
        read_native_message_with_limit, verify_client_auth_hmac, verify_server_auth_hmac,
        write_native_message,
    };

    #[test]
    fn audio_datagram_roundtrip_and_wire_validation() {
        let frame = NativeAudioFrame {
            seq: 42,
            timestamp_ms: 840,
            sample_rate: AUDIO_SAMPLE_RATE,
            channels: 2,
            codec: AudioCodec::Opus,
            payload: vec![0xFC, 0x11, 0x22, 0x33, 0x44],
        };
        let encoded = encode_audio_datagram(&frame).expect("encode audio datagram");
        assert_eq!(encoded.len(), QUIC_AUDIO_DATAGRAM_HEADER_BYTES + 5);
        assert_eq!(encoded[0], QUIC_DATAGRAM_TAG_AUDIO);

        let decoded = decode_audio_datagram(&encoded).expect("decode audio datagram");
        assert_eq!(decoded.seq, frame.seq);
        assert_eq!(decoded.timestamp_ms, frame.timestamp_ms);
        assert_eq!(decoded.sample_rate, frame.sample_rate);
        assert_eq!(decoded.channels, frame.channels);
        assert_eq!(decoded.codec, frame.codec);
        assert_eq!(decoded.payload, frame.payload);

        // Encoder rejection checks
        let mut bad_rate = frame.clone();
        bad_rate.sample_rate = 44_100;
        assert!(encode_audio_datagram(&bad_rate).is_err());

        let mut bad_ch = frame.clone();
        bad_ch.channels = 0;
        assert!(encode_audio_datagram(&bad_ch).is_err());

        let mut empty_pl = frame.clone();
        empty_pl.payload.clear();
        assert!(encode_audio_datagram(&empty_pl).is_err());

        let mut huge_pl = frame;
        huge_pl.payload = vec![0u8; MAX_AUDIO_OPUS_PACKET_BYTES + 1];
        assert!(encode_audio_datagram(&huge_pl).is_err());

        // Decoder raw wire rejection checks (malformed untrusted datagrams)
        assert!(decode_audio_datagram(&[]).is_err());
        assert!(decode_audio_datagram(&encoded[..QUIC_AUDIO_DATAGRAM_HEADER_BYTES]).is_err());

        let mut wrong_tag = encoded.to_vec();
        wrong_tag[0] = 0x99;
        assert!(decode_audio_datagram(&wrong_tag).is_err());

        let mut wire_bad_rate = encoded.to_vec();
        wire_bad_rate[9..13].copy_from_slice(&44_100u32.to_be_bytes());
        assert!(decode_audio_datagram(&wire_bad_rate).is_err());

        let mut wire_ch0 = encoded.to_vec();
        wire_ch0[13] = 0;
        assert!(decode_audio_datagram(&wire_ch0).is_err());

        let mut wire_ch3 = encoded.to_vec();
        wire_ch3[13] = 3;
        assert!(decode_audio_datagram(&wire_ch3).is_err());

        let mut wire_bad_codec = encoded.to_vec();
        wire_bad_codec[14] = 0xFE;
        assert!(decode_audio_datagram(&wire_bad_codec).is_err());

        let mut wire_oversized = encoded[..QUIC_AUDIO_DATAGRAM_HEADER_BYTES].to_vec();
        wire_oversized.extend(std::iter::repeat_n(0xAA, MAX_AUDIO_OPUS_PACKET_BYTES + 1));
        assert!(decode_audio_datagram(&wire_oversized).is_err());
    }

    #[test]
    fn lane_routing_matches_strict_allowlists_and_rejects_cross_lane_smuggling() {
        let client_msgs = vec![
            (QuicLaneId::Control, NativeMessage::Ping(1)),
            (QuicLaneId::Control, NativeMessage::ClipboardSet("hi".into())),
            (QuicLaneId::Control, NativeMessage::SelectMonitor(0)),
            (
                QuicLaneId::Input,
                NativeMessage::MouseEvent {
                    x: 10,
                    y: 20,
                    button_mask: 1,
                    wheel_delta_y: 0,
                    wheel_delta_x: 0,
                },
            ),
            (
                QuicLaneId::Input,
                NativeMessage::KeyEvent {
                    keysym: 0x0061,
                    pressed: true,
                },
            ),
            (
                QuicLaneId::Input,
                NativeMessage::RelativeMouseEvent {
                    dx: 5,
                    dy: -3,
                    button_mask: 0,
                    wheel_delta_y: 0,
                    wheel_delta_x: 0,
                },
            ),
            (
                QuicLaneId::Input,
                NativeMessage::PenEvent(NativePenEvent {
                    monitor_index: 0,
                    x: 10,
                    y: 10,
                    phase: PenPhase::Down,
                    pen_flags: 0,
                    pressure: 512,
                    tilt_x: 0,
                    tilt_y: 0,
                    rotation: 0,
                }),
            ),
            (
                QuicLaneId::Input,
                NativeMessage::PinchGestureEvent(NativePinchGestureEvent {
                    monitor_index: 0,
                    x: 10,
                    y: 10,
                    phase: PinchPhase::Update,
                    flags: 0,
                    scale_delta_ppm: 10_000,
                }),
            ),
            (
                QuicLaneId::Input,
                NativeMessage::TouchEvent(TouchEventPayload {
                    monitor_index: 0,
                    contacts: vec![TouchContact {
                        contact_id: 1,
                        phase: TouchPhase::Down,
                        flags: 0x03,
                        x: 100,
                        y: 200,
                        contact_width: 12,
                        contact_height: 12,
                        pressure: 512,
                    }],
                }),
            ),
            (
                QuicLaneId::Input,
                NativeMessage::GamepadEvent(GamepadEventPayload {
                    slot: 0,
                    connected: true,
                    buttons: 0x1000,
                    seq: 1,
                    ..Default::default()
                }),
            ),
            (
                QuicLaneId::Shell,
                NativeMessage::ShellControl(ShellControlPayload::Close { shell_id: 1 }),
            ),
            (
                QuicLaneId::Shell,
                NativeMessage::ShellInput(ShellIoPayload {
                    shell_id: 1,
                    data: b"ls\r".to_vec(),
                }),
            ),
            (
                QuicLaneId::Control,
                NativeMessage::FileTransferBegin(FileTransferBeginPayload {
                    transfer_id: 1,
                    direction: FileTransferDirection::Upload,
                    filename: "a.bin".into(),
                    total_bytes: 10,
                    sha256: None,
                    relative_path: None,
                    remote_dir: None,
                    resume_key: None,
                    resume_offset: None,
                    resume_prefix_sha256: None,
                }),
            ),
            (
                QuicLaneId::Bulk,
                NativeMessage::FileChunkUpload(FileChunkPayload {
                    transfer_id: 1,
                    seq: 0,
                    offset: 0,
                    eof: true,
                    data: b"abc".to_vec(),
                }),
            ),
        ];

        for (expected_lane, msg) in &client_msgs {
            assert_eq!(client_outbound_lane_for_message(msg), Some(*expected_lane));
            assert!(is_allowed_on_client_to_host_lane(*expected_lane, msg));
            assert_eq!(host_outbound_lane_for_message(msg), None);
            assert!(!is_allowed_on_client_to_host_lane(QuicLaneId::Media, msg));
            assert!(!is_allowed_on_client_to_host_lane(QuicLaneId::Audio, msg));
        }

        // Cross-lane smuggling rejected
        assert!(!is_allowed_on_client_to_host_lane(
            QuicLaneId::Control,
            &NativeMessage::FileChunkUpload(FileChunkPayload {
                transfer_id: 1,
                seq: 0,
                offset: 0,
                eof: true,
                data: vec![1],
            })
        ));
        assert!(!is_allowed_on_client_to_host_lane(
            QuicLaneId::Input,
            &NativeMessage::ShellInput(ShellIoPayload {
                shell_id: 1,
                data: b"rm".to_vec(),
            })
        ));

        let host_msgs = vec![
            (QuicLaneId::Control, NativeMessage::Pong(1)),
            (
                QuicLaneId::Control,
                NativeMessage::GamepadStatus(GamepadStatusPayload::default()),
            ),
            (
                QuicLaneId::Control,
                NativeMessage::ShellEvent(ShellEventPayload::PolicyChanged {
                    allowed: false,
                    message: None,
                }),
            ),
            (
                QuicLaneId::Shell,
                NativeMessage::ShellEvent(ShellEventPayload::Exited {
                    shell_id: 1,
                    exit_code: Some(0),
                    reason: None,
                }),
            ),
            (
                QuicLaneId::Shell,
                NativeMessage::ShellOutput(ShellIoPayload {
                    shell_id: 1,
                    data: b"ok".to_vec(),
                }),
            ),
            (
                QuicLaneId::Media,
                NativeMessage::FrameUpdate(NativeFrameUpdate {
                    seq: 1,
                    width: 100,
                    height: 100,
                    monitor_index: 0,
                    moves: vec![],
                    tiles: vec![],
                }),
            ),
            (
                QuicLaneId::Audio,
                NativeMessage::AudioFrame(NativeAudioFrame {
                    seq: 1,
                    timestamp_ms: 20,
                    sample_rate: AUDIO_SAMPLE_RATE,
                    channels: 2,
                    codec: AudioCodec::Opus,
                    payload: vec![1, 2, 3],
                }),
            ),
            (
                QuicLaneId::Bulk,
                NativeMessage::FileChunkData(FileChunkPayload {
                    transfer_id: 1,
                    seq: 0,
                    offset: 0,
                    eof: true,
                    data: vec![1, 2],
                }),
            ),
            // Download Accepted & Completed ride Bulk in strict FIFO order with FileChunkData.
            (
                QuicLaneId::Bulk,
                NativeMessage::FileTransferEvent(
                    crate::desktop::native_proto::FileTransferEventPayload {
                        transfer_id: 1,
                        direction: FileTransferDirection::Download,
                        phase: FileTransferPhase::Accepted,
                        filename: "a.bin".into(),
                        bytes_transferred: 0,
                        total_bytes: 10,
                        sha256: None,
                        saved_path: None,
                        error: None,
                        resume_offset: Some(0),
                        resume_prefix_sha256: None,
                    },
                ),
            ),
            (
                QuicLaneId::Bulk,
                NativeMessage::FileTransferEvent(
                    crate::desktop::native_proto::FileTransferEventPayload {
                        transfer_id: 1,
                        direction: FileTransferDirection::Download,
                        phase: FileTransferPhase::Completed,
                        filename: "a.bin".into(),
                        bytes_transferred: 10,
                        total_bytes: 10,
                        sha256: None,
                        saved_path: None,
                        error: None,
                        resume_offset: None,
                        resume_prefix_sha256: None,
                    },
                ),
            ),
            // Download Failed/Cancelled and Upload Accepted/Completed stay on fast Control lane.
            (
                QuicLaneId::Control,
                NativeMessage::FileTransferEvent(
                    crate::desktop::native_proto::FileTransferEventPayload {
                        transfer_id: 1,
                        direction: FileTransferDirection::Download,
                        phase: FileTransferPhase::Failed,
                        filename: "a.bin".into(),
                        bytes_transferred: 0,
                        total_bytes: 10,
                        sha256: None,
                        saved_path: None,
                        error: Some("err".into()),
                        resume_offset: None,
                        resume_prefix_sha256: None,
                    },
                ),
            ),
            (
                QuicLaneId::Control,
                NativeMessage::FileTransferEvent(
                    crate::desktop::native_proto::FileTransferEventPayload {
                        transfer_id: 2,
                        direction: FileTransferDirection::Upload,
                        phase: FileTransferPhase::Completed,
                        filename: "b.bin".into(),
                        bytes_transferred: 10,
                        total_bytes: 10,
                        sha256: None,
                        saved_path: None,
                        error: None,
                        resume_offset: None,
                        resume_prefix_sha256: None,
                    },
                ),
            ),
        ];

        for (expected_lane, msg) in &host_msgs {
            assert_eq!(host_outbound_lane_for_message(msg), Some(*expected_lane));
            assert!(is_allowed_on_host_to_client_lane(*expected_lane, msg));
            assert_eq!(client_outbound_lane_for_message(msg), None);
            assert!(!is_allowed_on_host_to_client_lane(QuicLaneId::Input, msg));
        }
        assert!(!is_allowed_on_host_to_client_lane(
            QuicLaneId::Media,
            &NativeMessage::Pong(1)
        ));
    }

    #[tokio::test]
    async fn quic_loopback_tls13_cert_bound_mutual_hmac_and_multilane_datagram_roundtrip() {
        let tmp = std::env::temp_dir().join(format!(
            "versyxdesk-m16-quic-unit-{}",
            uuid::Uuid::new_v4()
        ));
        let (cert_der, key_der, _fp) =
            load_or_generate_host_cert(&tmp).expect("generate self-signed cert");
        let expected_cert_sha = cert_sha256_bytes(&cert_der);
        let secret = "VXD-DEMO-QUIC-1234";

        // Confirm 0-RTT & session tickets are disabled on the underlying TLS configs
        let raw_server_tls =
            build_server_tls_config_with_alpn(cert_der.clone(), key_der.clone(), &[QUIC_ALPN])
                .expect("server tls");
        assert_eq!(raw_server_tls.max_early_data_size, 0);
        assert_eq!(raw_server_tls.send_tls13_tickets, 0);
        let raw_client_tls = build_client_tls_config_with_alpn(&[QUIC_ALPN]);
        assert!(!raw_client_tls.enable_early_data);

        let server_ep = bind_quic_server_endpoint(
            SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
            cert_der,
            key_der,
        )
        .expect("bind quic server");
        let port = server_ep.local_addr().expect("server addr").port();

        let server_task = tokio::spawn(async move {
            let incoming = server_ep.accept().await.expect("incoming conn");
            let conn = incoming.await.expect("accept quic conn");

            // Control bidi stream #0
            let (mut ctrl_send, mut ctrl_recv) = conn.accept_bi().await.expect("accept ctrl bi");
            assert_eq!(
                read_lane_header(&mut ctrl_recv).await.expect("ctrl lane"),
                QuicLaneId::Control
            );
            let server_nonce = [0xA5u8; 32];
            write_native_message(
                &mut ctrl_send,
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
            .expect("send hello");

            let auth = match read_native_message_with_limit(&mut ctrl_recv, 8192)
                .await
                .expect("read auth")
            {
                NativeMessage::ClientAuth(a) => a,
                other => panic!("expected ClientAuth, got {other:?}"),
            };
            assert!(verify_client_auth_hmac(
                secret,
                &expected_cert_sha,
                &server_nonce,
                &auth.client_nonce,
                &auth.hmac_sha256
            ));
            let server_hmac = compute_server_auth_hmac(
                secret,
                &expected_cert_sha,
                &server_nonce,
                &auth.client_nonce,
            );
            write_native_message(
                &mut ctrl_send,
                &NativeMessage::AuthResult(AuthResultPayload {
                    ok: true,
                    message: "ok".into(),
                    server_hmac,
                    width: 1920,
                    height: 1080,
                    ..Default::default()
                }),
            )
            .await
            .expect("send auth result");

            // Accept client's post-auth Input uni stream
            let mut input_recv = conn.accept_uni().await.expect("accept input uni");
            assert_eq!(
                read_lane_header(&mut input_recv).await.expect("input lane"),
                QuicLaneId::Input
            );
            let input_msg = read_native_message_with_limit(&mut input_recv, 4096)
                .await
                .expect("read mouse");
            assert!(is_allowed_on_client_to_host_lane(
                QuicLaneId::Input,
                &input_msg
            ));

            // Send an unreliable Opus audio datagram back to client
            let audio_frame = NativeAudioFrame {
                seq: 7,
                timestamp_ms: 140,
                sample_rate: AUDIO_SAMPLE_RATE,
                channels: 2,
                codec: AudioCodec::Opus,
                payload: vec![0xAA, 0xBB, 0xCC, 0xDD],
            };
            assert_eq!(
                try_send_audio_datagram(&conn, &audio_frame),
                AudioDatagramSendResult::Sent
            );

            // Oversized valid Opus packet (> max_datagram_size) cleanly triggers FallbackToStream
            let oversized_audio = NativeAudioFrame {
                seq: 8,
                timestamp_ms: 160,
                sample_rate: AUDIO_SAMPLE_RATE,
                channels: 2,
                codec: AudioCodec::Opus,
                payload: vec![0x55; MAX_AUDIO_OPUS_PACKET_BYTES],
            };
            assert_eq!(
                try_send_audio_datagram(&conn, &oversized_audio),
                AudioDatagramSendResult::FallbackToStream
            );

            // Wait for client graceful close
            let _ = conn.closed().await;
            server_ep.close(VarInt::from_u32(QUIC_ERR_GRACEFUL_CLOSE), b"done");
        });

        let (client_ep, conn) =
            connect_quic_peer("127.0.0.1", port, Duration::from_secs(5))
                .await
                .expect("connect quic");
        let observed_cert_sha =
            extract_quic_peer_cert_sha256(&conn).expect("extract peer cert sha256");
        assert_eq!(observed_cert_sha, expected_cert_sha);

        let (mut ctrl_send, mut ctrl_recv) = conn.open_bi().await.expect("open ctrl bi");
        write_lane_header(&mut ctrl_send, QuicLaneId::Control)
            .await
            .expect("write ctrl lane");

        let hello = match read_native_message_with_limit(&mut ctrl_recv, 8192)
            .await
            .expect("read hello")
        {
            NativeMessage::ServerHello(h) => h,
            other => panic!("expected ServerHello, got {other:?}"),
        };
        let client_nonce = [0x5Au8; 32];
        let proof = compute_client_auth_hmac(secret, &observed_cert_sha, &hello.nonce, &client_nonce);
        write_native_message(
            &mut ctrl_send,
            &NativeMessage::ClientAuth(ClientAuthPayload {
                hmac_sha256: proof,
                client_nonce,
                client_name: "QuicTestClient".into(),
                preferred_quality: 82,
                ..Default::default()
            }),
        )
        .await
        .expect("send auth");

        let auth_res = match read_native_message_with_limit(&mut ctrl_recv, 8192)
            .await
            .expect("read auth res")
        {
            NativeMessage::AuthResult(r) => r,
            other => panic!("expected AuthResult, got {other:?}"),
        };
        assert!(auth_res.ok);
        assert!(verify_server_auth_hmac(
            secret,
            &observed_cert_sha,
            &hello.nonce,
            &client_nonce,
            &auth_res.server_hmac
        ));

        // Open independent Input uni stream and send MouseEvent
        let mut input_send = conn.open_uni().await.expect("open input uni");
        write_lane_header(&mut input_send, QuicLaneId::Input)
            .await
            .expect("write input lane");
        write_native_message(
            &mut input_send,
            &NativeMessage::MouseEvent {
                x: 320,
                y: 240,
                button_mask: 1,
                wheel_delta_y: 0,
                wheel_delta_x: 0,
            },
        )
        .await
        .expect("write mouse");

        // Receive unreliable Opus audio datagram from server
        let dgram = tokio::time::timeout(Duration::from_secs(3), conn.read_datagram())
            .await
            .expect("datagram timeout")
            .expect("read datagram");
        let decoded = decode_audio_datagram(&dgram).expect("decode audio dgram");
        assert_eq!(decoded.seq, 7);
        assert_eq!(decoded.payload, vec![0xAA, 0xBB, 0xCC, 0xDD]);

        let tel = read_quic_connection_telemetry(&conn);
        assert!(tel.rtt_ms >= 1);
        assert!(tel.cwnd_bytes > 0);

        conn.close(VarInt::from_u32(QUIC_ERR_GRACEFUL_CLOSE), b"test-done");
        client_ep.close(VarInt::from_u32(QUIC_ERR_GRACEFUL_CLOSE), b"test-done");
        let _ = server_task.await;
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn quic_rejects_wrong_or_missing_alpn_and_handles_connect_errors_and_ipv6() {
        let tmp = std::env::temp_dir().join(format!(
            "versyxdesk-m16-quic-alpn-{}",
            uuid::Uuid::new_v4()
        ));
        let (cert_der, key_der, _) = load_or_generate_host_cert(&tmp).unwrap();

        let server_ep = bind_quic_server_endpoint(
            SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
            cert_der.clone(),
            key_der.clone(),
        )
        .expect("bind v4 quic server");
        let port = server_ep.local_addr().unwrap().port();
        let accept_task = tokio::spawn({
            let ep = server_ep.clone();
            async move {
                while let Some(inc) = ep.accept().await {
                    let _ = inc.await;
                }
            }
        });

        // 1. Mismatched ALPN (`h3`) and empty ALPN must both be rejected by TLS 1.3 handshake
        for bad_alpn in [&[b"h3".as_slice()][..], &[][..]] {
            let bad_tls = build_client_tls_config_with_alpn(bad_alpn);
            let bad_crypto = QuicClientConfig::try_from(bad_tls).unwrap();
            let mut ep = Endpoint::client(SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0))
                .unwrap();
            ep.set_default_client_config(quinn::ClientConfig::new(Arc::new(bad_crypto)));
            let connecting = ep
                .connect(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port), "versyxdesk.local")
                .unwrap();
            let res = tokio::time::timeout(Duration::from_secs(3), connecting).await;
            assert!(
                matches!(res, Ok(Err(_))),
                "server must reject QUIC handshake with ALPN {bad_alpn:?}, got {res:?}"
            );
            ep.close(VarInt::from_u32(QUIC_ERR_GRACEFUL_CLOSE), b"done");
        }
        server_ep.close(VarInt::from_u32(QUIC_ERR_GRACEFUL_CLOSE), b"done");
        accept_task.abort();

        // 2. connect_quic_peer validation & timeout
        assert!(connect_quic_peer("", 4685, Duration::from_secs(1)).await.is_err());
        assert!(connect_quic_peer("127.0.0.1", 0, Duration::from_secs(1)).await.is_err());
        // Unbound UDP port times out cleanly within budget
        let unbound_udp = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let closed_port = unbound_udp.local_addr().unwrap().port();
        drop(unbound_udp);
        let t0 = std::time::Instant::now();
        assert!(
            connect_quic_peer("127.0.0.1", closed_port, Duration::from_millis(350))
                .await
                .is_err()
        );
        assert!(t0.elapsed() < Duration::from_secs(2));

        // 3. Bracketed IPv6 loopback (`[::1]`) connects cleanly when IPv6 loopback is available
        if let Ok(v6_ep) = bind_quic_server_endpoint(
            SocketAddr::new(IpAddr::V6(Ipv6Addr::LOCALHOST), 0),
            cert_der,
            key_der,
        ) {
            let v6_port = v6_ep.local_addr().unwrap().port();
            let v6_accept = tokio::spawn({
                let ep = v6_ep.clone();
                async move {
                    if let Some(inc) = ep.accept().await {
                        let _ = inc.await;
                    }
                }
            });
            let (c_ep, c_conn) = connect_quic_peer("[::1]", v6_port, Duration::from_secs(3))
                .await
                .expect("bracketed IPv6 loopback QUIC connect");
            assert!(extract_quic_peer_cert_sha256(&c_conn).is_ok());
            c_conn.close(VarInt::from_u32(QUIC_ERR_GRACEFUL_CLOSE), b"done");
            c_ep.close(VarInt::from_u32(QUIC_ERR_GRACEFUL_CLOSE), b"done");
            v6_ep.close(VarInt::from_u32(QUIC_ERR_GRACEFUL_CLOSE), b"done");
            let _ = v6_accept.await;
        }

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn tailscale_ip_detection_and_mtu_cap_cover_cgnat_ula_and_lan_boundaries() {
        // Tailscale IPv4 CGNAT (100.64.0.0/10)
        assert!(is_tailscale_ip(IpAddr::V4(Ipv4Addr::new(100, 64, 0, 1))));
        assert!(is_tailscale_ip(IpAddr::V4(Ipv4Addr::new(100, 127, 255, 254))));
        assert_eq!(
            quic_mtu_upper_bound_for_peer(IpAddr::V4(Ipv4Addr::new(100, 64, 0, 10))),
            Some(QUIC_TAILSCALE_IPV4_MTU_UPPER_BOUND)
        );
        // Outside 100.64.0.0/10
        assert!(!is_tailscale_ip(IpAddr::V4(Ipv4Addr::new(100, 63, 255, 255))));
        assert!(!is_tailscale_ip(IpAddr::V4(Ipv4Addr::new(100, 128, 0, 0))));
        assert!(!is_tailscale_ip(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 10))));
        assert_eq!(
            quic_mtu_upper_bound_for_peer(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 10))),
            None
        );
        // IPv4-mapped IPv6 CGNAT (dual-stack listener)
        let mapped_ts = IpAddr::V6(Ipv4Addr::new(100, 99, 1, 2).to_ipv6_mapped());
        assert!(is_tailscale_ip(mapped_ts));
        assert_eq!(
            quic_mtu_upper_bound_for_peer(mapped_ts),
            Some(QUIC_TAILSCALE_IPV4_MTU_UPPER_BOUND)
        );
        let mapped_lan = IpAddr::V6(Ipv4Addr::new(192, 0, 2, 20).to_ipv6_mapped());
        assert!(!is_tailscale_ip(mapped_lan));
        assert_eq!(quic_mtu_upper_bound_for_peer(mapped_lan), None);
        // Tailscale IPv6 ULA (fd7a:115c:a1e0::/48)
        let ts_v6: IpAddr = "fd7a:115c:a1e0::1234".parse().unwrap();
        assert!(is_tailscale_ip(ts_v6));
        assert_eq!(
            quic_mtu_upper_bound_for_peer(ts_v6),
            Some(QUIC_TAILSCALE_IPV6_MTU_UPPER_BOUND)
        );
        let other_v6: IpAddr = "2001:db8::1".parse().unwrap();
        assert!(!is_tailscale_ip(other_v6));
        assert_eq!(quic_mtu_upper_bound_for_peer(other_v6), None);

        // MTU-capped configs build cleanly
        assert!(build_quic_transport_config_with_mtu_cap(true, Some(QUIC_TAILSCALE_SAFE_MTU_UPPER_BOUND)).is_ok());
        assert!(build_quic_client_config_with_mtu_cap(Some(QUIC_TAILSCALE_IPV4_MTU_UPPER_BOUND)).is_ok());
    }
}
