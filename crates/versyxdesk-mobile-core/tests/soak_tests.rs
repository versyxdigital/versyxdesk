//! Deterministic mobile-core-to-host loopback soak & resilience suite.
//!
//! Verifies end-to-end Versyx Native v2 TLS 1.3 + QUIC failover, hardware video decode error
//! step-down (`HEVC -> H.264 -> Lossless Tiles`) with RGBA recovery, high-frequency media bursts
//! with strict zero-leak `Arc`/`Weak` teardown assertions, and `set_network_changed()` reconnect
//! wakeup — completing deterministically in well under 10 seconds with zero external network I/O.

use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};
use tokio::net::TcpListener;
use tokio::sync::Notify;
use tokio_rustls::TlsAcceptor;
use versyxdesk_core::desktop::audio::{
    AUDIO_FRAME_INTERLEAVED_SAMPLES, AUDIO_SAMPLE_RATE, NativeAudioEncoder,
};
use versyxdesk_core::desktop::native_proto::{
    ActiveVideoCodec, AudioCodec, AuthResultPayload, CursorBitmapEncoding, NativeAudioFrame,
    NativeCursorShapeUpdate, NativeFrameUpdate, NativeMessage, NativeVideoFrame,
    ServerHelloPayload, StandardCursorKind, VideoCodecMode, VideoCodecStatusPayload,
    build_server_tls_config, cert_sha256_bytes, compute_server_auth_hmac,
    encode_dirty_tile_from_rgba, load_or_generate_host_cert, read_native_message,
    read_native_message_with_limit, verify_client_auth_hmac, write_native_message,
};
use versyxdesk_core::desktop::quic_transport::{
    QuicLaneId, build_quic_server_config, encode_audio_datagram, read_lane_header,
    write_lane_header,
};
use versyxdesk_mobile_core::{
    MobileActiveTransport, MobileActiveVideoCodec, MobileAnnotationStatus, MobileAudioPacket,
    MobileAudioStatus, MobileCursorShape, MobileDesktopSession, MobileDisplayModeResponse,
    MobileFileTransferAck, MobileGamepadReport, MobileGamepadStatus, MobileHdrToneMap,
    MobileHostConfig, MobileMonitorInfo, MobileOpusDecoder, MobilePrivacyCurtainStatus,
    MobileProtocol, MobileRdpSecurity, MobileRgbaFrame, MobileSessionCapabilities,
    MobileSessionObserver, MobileSessionState, MobileShellEvent, MobileSupportChatMessage,
    MobileTelemetry, MobileTileOverlay, MobileTouchContact, MobileTouchPhase, MobileTransportMode,
    MobileVideoCodecConfig, MobileVideoCodecMode, MobileVideoCodecStatus, MobileVideoFrame,
    init_mobile_core, parse_annex_b_access_unit,
};

const SOAK_TOKEN: &str = "VXD-DEMO-SOAK-TOKEN";

struct TempDirGuard(std::path::PathBuf);
impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn unique_temp_dir(tag: &str) -> TempDirGuard {
    let dir = std::env::temp_dir().join(format!(
        "versyxdesk-soak-{tag}-{}-{}",
        std::process::id(),
        rand::random::<u64>()
    ));
    let _ = std::fs::create_dir_all(&dir);
    TempDirGuard(dir)
}

fn soak_host_config(port: u16, transport_mode: MobileTransportMode) -> MobileHostConfig {
    MobileHostConfig {
        protocol: MobileProtocol::Native,
        hostname: "127.0.0.1".into(),
        port,
        name: Some("SoakLab".into()),
        username: None,
        password: Some(SOAK_TOKEN.into()),
        domain: None,
        rdp_security: MobileRdpSecurity::Any,
        ignore_cert: false,
        pinned_cert_sha256: None,
        transport_mode,
        width: 128,
        height: 96,
        dpi: 96,
        enable_audio: true,
        ssh_tunnel: None,
        client_name: Some("VersyxDesk Mobile Soak".into()),
        hardware_video_h264: true,
        hardware_video_hevc: true,
        multi_monitor_video: false,
        initial_video_config: Some(MobileVideoCodecConfig {
            mode: MobileVideoCodecMode::Hevc,
            max_bitrate_kbps: 4000,
            lossless_text_refinement: true,
            hdr_tone_map: MobileHdrToneMap::Aces,
            min_bitrate_kbps: 300,
            max_fps: 30,
            keyframe_interval_secs: 4,
            low_bandwidth_profile: true,
        }),
        auto_reconnect: false,
        enable_touch_input: true,
        enable_gamepad: true,
        enable_mobile_abr: true,
    }
}

/// Bind a loopback QUIC UDP endpoint and TCP listener on the exact same port so tests exercise
/// real `versyxdesk-host` dual-stack port sharing under `MobileTransportMode::Auto`.
///
/// Windows Hyper-V / WinNAT reserves disjoint ~700-port TCP vs. UDP exclusion blocks, so sequential
/// OS-ephemeral `127.0.0.1:0` binds can all land inside a UDP exclusion range (`WSAEACCES`). We try
/// a quick OS-ephemeral pass first, then fall back to wide prime-strided (`1009`) probing across
/// `15000..=59000` so every step jumps well past any exclusion block.
async fn bind_dual_loopback_listeners(
    quic_cfg: quinn::ServerConfig,
) -> (quinn::Endpoint, TcpListener, u16) {
    // Fast path: OS-assigned ephemeral TCP port + matching UDP port.
    for _ in 0..4 {
        if let Ok(tcp) = TcpListener::bind("127.0.0.1:0").await {
            let port = tcp.local_addr().unwrap().port();
            let udp_addr = SocketAddr::from(([127, 0, 0, 1], port));
            if let Ok(endpoint) = quinn::Endpoint::server(quic_cfg.clone(), udp_addr) {
                return (endpoint, tcp, port);
            }
        }
    }

    // Fallback: wide prime-strided probing across 15000..=59000 (stride 1009 > 700-port WinNAT ranges).
    static PROBE_SEQ: AtomicU64 = AtomicU64::new(0);
    const PORT_MIN: u64 = 15_000;
    const PORT_RANGE: u64 = 44_001; // 15_000..=59_000 inclusive; coprime to 1009
    const PRIME_STRIDE: u64 = 1_009;

    let seq = PROBE_SEQ.fetch_add(1, Ordering::Relaxed);
    let seed = u64::from(std::process::id())
        .wrapping_mul(31)
        .wrapping_add(seq.wrapping_mul(131))
        .wrapping_add(rand::random::<u64>());
    let start_offset = seed % PORT_RANGE;

    for step in 0..64u64 {
        let port = (PORT_MIN + (start_offset + step.wrapping_mul(PRIME_STRIDE)) % PORT_RANGE) as u16;
        let addr = SocketAddr::from(([127, 0, 0, 1], port));
        if let Ok(tcp) = TcpListener::bind(addr).await
            && let Ok(endpoint) = quinn::Endpoint::server(quic_cfg.clone(), addr)
        {
            return (endpoint, tcp, port);
        }
    }

    panic!("failed to bind shared TCP+UDP loopback port after ephemeral + 64 strided attempts");
}

/// Lightweight bounded-RAM observer using atomic counters for high-frequency media bursts so soak
/// tests never accumulate unbounded frame buffers while still validating decoded samples and pixels.
struct SoakObserver {
    video_count: AtomicU64,
    tile_count: AtomicU64,
    rgba_count: AtomicU64,
    cursor_count: AtomicU64,
    audio_count: AtomicU64,
    ready_count: AtomicU64,
    annex_b_checked: AtomicU64,
    opus_checked: AtomicU64,
    state: Mutex<SoakObserverState>,
    opus_decoder: Arc<MobileOpusDecoder>,
    notify: Notify,
}

#[derive(Default)]
struct SoakObserverState {
    states: Vec<MobileSessionState>,
    last_ready: Option<MobileSessionCapabilities>,
    codec_statuses: Vec<MobileVideoCodecStatus>,
    last_rgba_sample: Option<[u8; 4]>,
    last_rgba_dims: Option<(u32, u32)>,
    errors: Vec<String>,
}

impl SoakObserver {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            video_count: AtomicU64::new(0),
            tile_count: AtomicU64::new(0),
            rgba_count: AtomicU64::new(0),
            cursor_count: AtomicU64::new(0),
            audio_count: AtomicU64::new(0),
            ready_count: AtomicU64::new(0),
            annex_b_checked: AtomicU64::new(0),
            opus_checked: AtomicU64::new(0),
            state: Mutex::new(SoakObserverState::default()),
            opus_decoder: MobileOpusDecoder::new().expect("create soak opus decoder"),
            notify: Notify::new(),
        })
    }

    async fn wait_until<F>(&self, timeout: Duration, mut pred: F)
    where
        F: FnMut(&Self, &SoakObserverState) -> bool,
    {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            {
                let st = self.state.lock().unwrap();
                if pred(self, &st) {
                    return;
                }
            }
            let now = tokio::time::Instant::now();
            if now >= deadline {
                let st = self.state.lock().unwrap();
                panic!(
                    "Soak observer timed out: ready={} video={} tile={} rgba={} cursor={} audio={} states={:?} codecs={:?} errors={:?}",
                    self.ready_count.load(Ordering::Relaxed),
                    self.video_count.load(Ordering::Relaxed),
                    self.tile_count.load(Ordering::Relaxed),
                    self.rgba_count.load(Ordering::Relaxed),
                    self.cursor_count.load(Ordering::Relaxed),
                    self.audio_count.load(Ordering::Relaxed),
                    st.states,
                    st.codec_statuses,
                    st.errors,
                );
            }
            let _ = tokio::time::timeout(deadline - now, self.notify.notified()).await;
        }
    }
}

impl MobileSessionObserver for SoakObserver {
    fn on_state_changed(&self, state: MobileSessionState) {
        self.state.lock().unwrap().states.push(state);
        self.notify.notify_waiters();
    }

    fn on_ready(&self, caps: MobileSessionCapabilities) {
        self.ready_count.fetch_add(1, Ordering::Relaxed);
        self.state.lock().unwrap().last_ready = Some(caps);
        self.notify.notify_waiters();
    }

    fn on_video_frame(&self, frame: MobileVideoFrame) {
        let count = self.video_count.load(Ordering::Relaxed) + 1;
        // Sample Annex-B NAL parser across the burst without bloating CPU time.
        if count == 1 || count.is_multiple_of(25) {
            let parsed = parse_annex_b_access_unit(frame.codec, frame.annex_b)
                .expect("valid soak Annex-B access unit");
            assert!(!parsed.avcc_sample_data.is_empty());
            assert!(!parsed.csd0.is_empty());
            self.annex_b_checked.fetch_add(1, Ordering::Release);
        }
        self.video_count.fetch_add(1, Ordering::Release);
        self.notify.notify_waiters();
    }

    fn on_tile_overlay(&self, overlay: MobileTileOverlay) {
        assert!(!overlay.tiles.is_empty());
        self.tile_count.fetch_add(1, Ordering::Relaxed);
        self.notify.notify_waiters();
    }

    fn on_rgba_frame(&self, frame: MobileRgbaFrame) {
        if frame.rgba.len() >= 4 {
            let mut st = self.state.lock().unwrap();
            st.last_rgba_sample = Some([frame.rgba[0], frame.rgba[1], frame.rgba[2], frame.rgba[3]]);
            st.last_rgba_dims = Some((frame.width, frame.height));
        }
        self.rgba_count.fetch_add(1, Ordering::Relaxed);
        self.notify.notify_waiters();
    }

    fn on_cursor_shape(&self, _cursor: MobileCursorShape) {
        self.cursor_count.fetch_add(1, Ordering::Relaxed);
        self.notify.notify_waiters();
    }

    fn on_audio_packet(&self, packet: MobileAudioPacket) {
        let count = self.audio_count.load(Ordering::Relaxed) + 1;
        if (count == 1 || count.is_multiple_of(15))
            && let MobileAudioPacket::Opus { payload, .. } = packet
        {
            let pcm = self
                .opus_decoder
                .decode_frame(payload)
                .expect("decode soak opus frame");
            assert_eq!(pcm.len(), AUDIO_FRAME_INTERLEAVED_SAMPLES);
            assert!(pcm.iter().all(|s| s.is_finite()));
            self.opus_checked.fetch_add(1, Ordering::Release);
        }
        self.audio_count.fetch_add(1, Ordering::Release);
        self.notify.notify_waiters();
    }

    fn on_audio_status(&self, _status: MobileAudioStatus) {}
    fn on_monitors_changed(
        &self,
        _monitors: Vec<MobileMonitorInfo>,
        _active_monitor: u32,
        _width: u32,
        _height: u32,
    ) {
    }
    fn on_clipboard_text(&self, _text: String) {}
    fn on_clipboard_image(&self, _png_bytes: Vec<u8>, _width: u32, _height: u32) {}
    fn on_telemetry(&self, _telemetry: MobileTelemetry) {}

    fn on_video_codec_status(&self, status: MobileVideoCodecStatus) {
        self.state.lock().unwrap().codec_statuses.push(status);
        self.notify.notify_waiters();
    }

    fn on_gamepad_status(&self, _status: MobileGamepadStatus) {}
    fn on_privacy_curtain_status(&self, _status: MobilePrivacyCurtainStatus) {}
    fn on_annotation_status(&self, _status: MobileAnnotationStatus) {}
    fn on_support_chat(&self, _message: MobileSupportChatMessage) {}
    fn on_shell_event(&self, _event: MobileShellEvent) {}
    fn on_file_transfer_ack(&self, _ack: MobileFileTransferAck) {}
    fn on_display_mode_update(&self, _response: MobileDisplayModeResponse) {}

    fn on_error(&self, message: String) {
        self.state.lock().unwrap().errors.push(message);
        self.notify.notify_waiters();
    }
}

async fn perform_tcp_server_handshake<S>(
    stream: &mut S,
    cert_sha: &[u8; 32],
    host_name: &str,
    width: u32,
    height: u32,
) where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    let server_nonce = [0x42u8; 32];
    write_native_message(
        stream,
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
    .expect("write ServerHello");

    let auth = match read_native_message_with_limit(stream, 8192)
        .await
        .expect("read ClientAuth")
    {
        NativeMessage::ClientAuth(a) => a,
        other => panic!("expected ClientAuth, got {other:?}"),
    };
    assert!(verify_client_auth_hmac(
        SOAK_TOKEN,
        cert_sha,
        &server_nonce,
        &auth.client_nonce,
        &auth.hmac_sha256,
    ));

    let server_hmac =
        compute_server_auth_hmac(SOAK_TOKEN, cert_sha, &server_nonce, &auth.client_nonce);
    write_native_message(
        stream,
        &NativeMessage::AuthResult(AuthResultPayload {
            ok: true,
            message: "ok".into(),
            server_hmac,
            host_name: host_name.into(),
            width,
            height,
            audio_supported: true,
            audio_allowed: true,
            cursor_shape_supported: true,
            video_h264_supported: true,
            video_hevc_supported: true,
            relative_mouse_supported: true,
            touch_input_supported: true,
            gamepad_supported: true,
            gamepad_allowed: true,
            gamepad_driver_available: true,
            mobile_abr_supported: true,
            ..Default::default()
        }),
    )
    .await
    .expect("write AuthResult");
}

async fn assert_weak_released<T>(weak: &Weak<T>, label: &str) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    loop {
        if weak.strong_count() == 0 {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "Leaked Arc reference detected for {label}: strong_count={}",
            weak.strong_count()
        );
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
}

/// Minimal valid HEVC Annex-B keyframe (VPS + SPS + PPS + IDR_W_RADL) for `parse_annex_b_access_unit`.
fn sample_hevc_annex_b() -> Vec<u8> {
    vec![
        0, 0, 0, 1, 0x40, 0x01, 0x0C, 0x01, // VPS (type 32)
        0, 0, 0, 1, 0x42, 0x01, 0x01, 0x01, // SPS (type 33)
        0, 0, 0, 1, 0x44, 0x01, 0xC1, 0x72, // PPS (type 34)
        0, 0, 0, 1, 0x26, 0x01, 0xAF, 0xDE, // IDR_W_RADL (type 19)
    ]
}

/// Minimal valid H.264 Annex-B keyframe (SPS + PPS + IDR) for `parse_annex_b_access_unit`.
fn sample_h264_annex_b() -> Vec<u8> {
    vec![
        0, 0, 0, 1, 0x67, 0x42, 0xE0, 0x1F, // SPS (type 7)
        0, 0, 0, 1, 0x68, 0xCE, 0x3C, 0x80, // PPS (type 8)
        0, 0, 0, 1, 0x65, 0x88, 0x84, 0x21, // IDR (type 5)
    ]
}

#[tokio::test]
async fn soak_quic_healthy_and_auto_failover_to_tcp_tls13() {
    init_mobile_core();
    let dir = unique_temp_dir("quic-failover");
    let (cert_der, key_der, fp_hex) =
        load_or_generate_host_cert(&dir.0).expect("generate soak cert");
    let cert_sha = cert_sha256_bytes(&cert_der);

    // ------------------------------------------------------------------------
    // Subtest A: Auto QUIC -> TCP TLS 1.3 failover when UDP QUIC is blocked/absent
    // ------------------------------------------------------------------------
    {
        let acceptor = TlsAcceptor::from(
            build_server_tls_config(cert_der.clone(), key_der.clone()).expect("server tls"),
        );
        let tcp_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = tcp_listener.local_addr().unwrap().port();
        // Hold an unread UDP socket on the same port to simulate a silent UDP firewall blackhole.
        let _udp_blackhole = tokio::net::UdpSocket::bind(("127.0.0.1", port)).await.ok();
        let (got_input_tx, got_input_rx) = tokio::sync::oneshot::channel::<bool>();

        let server_task = tokio::spawn(async move {
            let (tcp, _) = tcp_listener.accept().await.unwrap();
            let mut tls = acceptor.accept(tcp).await.unwrap();
            perform_tcp_server_handshake(&mut tls, &cert_sha, "FailoverTcpHost", 128, 96).await;

            write_native_message(
                &mut tls,
                &NativeMessage::VideoCodecStatus(VideoCodecStatusPayload {
                    active_codec: ActiveVideoCodec::H264,
                    hardware_accelerated: true,
                    h264_supported: true,
                    ..Default::default()
                }),
            )
            .await
            .unwrap();
            write_native_message(
                &mut tls,
                &NativeMessage::VideoFrame(NativeVideoFrame {
                    monitor_index: 0,
                    codec: ActiveVideoCodec::H264,
                    width: 128,
                    height: 96,
                    seq: 1,
                    is_keyframe: true,
                    bitrate_kbps: 2000,
                    data: sample_h264_annex_b(),
                }),
            )
            .await
            .unwrap();

            let mut got_input_tx = Some(got_input_tx);
            while let Ok(msg) = read_native_message(&mut tls).await {
                if let NativeMessage::RelativeMouseEvent { dx: 5, dy: -3, .. } = msg
                    && let Some(tx) = got_input_tx.take()
                {
                    let _ = tx.send(true);
                    break;
                }
            }
        });

        let observer = SoakObserver::new();
        let mut cfg = soak_host_config(port, MobileTransportMode::Auto);
        cfg.pinned_cert_sha256 = Some(fp_hex.clone());
        let session = MobileDesktopSession::connect(cfg, observer.clone()).expect("connect auto");

        observer
            .wait_until(Duration::from_secs(4), |obs, st| {
                st.last_ready.is_some() && obs.video_count.load(Ordering::Relaxed) >= 1
            })
            .await;

        {
            let st = observer.state.lock().unwrap();
            let caps = st.last_ready.as_ref().unwrap();
            assert_eq!(caps.active_transport, MobileActiveTransport::Tcp);
            assert_eq!(caps.host_name, "FailoverTcpHost");
        }
        assert!(session.send_relative_mouse(5, -3, 0, 0, 0));
        assert!(tokio::time::timeout(Duration::from_secs(2), got_input_rx)
            .await
            .unwrap()
            .unwrap());

        session.disconnect();
        let weak_session = Arc::downgrade(&session);
        let weak_observer = Arc::downgrade(&observer);
        drop(session);
        drop(observer);
        assert_weak_released(&weak_session, "failover-session").await;
        assert_weak_released(&weak_observer, "failover-observer").await;
        let _ = tokio::time::timeout(Duration::from_secs(2), server_task).await;
    }

    // ------------------------------------------------------------------------
    // Subtest B: Auto connects over QUIC UDP when healthy (Media uni + Opus datagram)
    // ------------------------------------------------------------------------
    {
        let quic_cfg = build_quic_server_config(cert_der.clone(), key_der.clone())
            .expect("quic server cfg");
        let (endpoint, _tcp_standby, port) = bind_dual_loopback_listeners(quic_cfg).await;

        let server_task = tokio::spawn(async move {
            let incoming = endpoint.accept().await.expect("accept quic");
            let conn = incoming.await.expect("quic handshake");
            let (mut ctrl_send, mut ctrl_recv) = conn.accept_bi().await.expect("accept control bi");
            assert_eq!(
                read_lane_header(&mut ctrl_recv).await.unwrap(),
                QuicLaneId::Control
            );

            let server_nonce = [0x71u8; 32];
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
            .unwrap();
            let auth = match read_native_message_with_limit(&mut ctrl_recv, 8192)
                .await
                .unwrap()
            {
                NativeMessage::ClientAuth(a) => a,
                other => panic!("expected ClientAuth, got {other:?}"),
            };
            assert!(verify_client_auth_hmac(
                SOAK_TOKEN,
                &cert_sha,
                &server_nonce,
                &auth.client_nonce,
                &auth.hmac_sha256,
            ));
            let server_hmac =
                compute_server_auth_hmac(SOAK_TOKEN, &cert_sha, &server_nonce, &auth.client_nonce);
            write_native_message(
                &mut ctrl_send,
                &NativeMessage::AuthResult(AuthResultPayload {
                    ok: true,
                    message: "ok".into(),
                    server_hmac,
                    host_name: "AutoQuicHost".into(),
                    width: 128,
                    height: 96,
                    audio_supported: true,
                    audio_allowed: true,
                    video_h264_supported: true,
                    video_hevc_supported: true,
                    mobile_abr_supported: true,
                    ..Default::default()
                }),
            )
            .await
            .unwrap();

            let mut media = conn.open_uni().await.expect("open media uni");
            write_lane_header(&mut media, QuicLaneId::Media)
                .await
                .unwrap();
            write_native_message(
                &mut media,
                &NativeMessage::VideoFrame(NativeVideoFrame {
                    monitor_index: 0,
                    codec: ActiveVideoCodec::Hevc,
                    width: 128,
                    height: 96,
                    seq: 1,
                    is_keyframe: true,
                    bitrate_kbps: 2500,
                    data: sample_hevc_annex_b(),
                }),
            )
            .await
            .unwrap();

            let mut opus_enc = NativeAudioEncoder::new().unwrap();
            let opus_bytes = opus_enc
                .encode_frame(&vec![0.03f32; AUDIO_FRAME_INTERLEAVED_SAMPLES])
                .unwrap();
            let dgram = encode_audio_datagram(&NativeAudioFrame {
                seq: 1,
                timestamp_ms: 0,
                codec: AudioCodec::Opus,
                sample_rate: AUDIO_SAMPLE_RATE,
                channels: 2,
                payload: opus_bytes,
            })
            .unwrap();
            let _ = conn.send_datagram(dgram);

            let _ = tokio::time::timeout(Duration::from_secs(3), conn.closed()).await;
        });

        let observer = SoakObserver::new();
        let mut cfg = soak_host_config(port, MobileTransportMode::Auto);
        cfg.pinned_cert_sha256 = Some(fp_hex.clone());
        let session = MobileDesktopSession::connect(cfg, observer.clone()).expect("connect quic");

        observer
            .wait_until(Duration::from_secs(4), |obs, st| {
                st.last_ready.is_some()
                    && obs.video_count.load(Ordering::Relaxed) >= 1
                    && obs.audio_count.load(Ordering::Relaxed) >= 1
            })
            .await;

        {
            let st = observer.state.lock().unwrap();
            let caps = st.last_ready.as_ref().unwrap();
            assert_eq!(caps.active_transport, MobileActiveTransport::Quic);
            assert_eq!(caps.host_name, "AutoQuicHost");
        }
        assert!(observer.annex_b_checked.load(Ordering::Acquire) >= 1);
        assert!(observer.opus_checked.load(Ordering::Acquire) >= 1);

        session.disconnect();
        let weak_session = Arc::downgrade(&session);
        let weak_observer = Arc::downgrade(&observer);
        drop(session);
        drop(observer);
        assert_weak_released(&weak_session, "quic-session").await;
        assert_weak_released(&weak_observer, "quic-observer").await;
        let _ = tokio::time::timeout(Duration::from_secs(2), server_task).await;
    }

    // ------------------------------------------------------------------------
    // Subtest C: Auto MUST fail closed on pinned cert mismatch (zero downgrade)
    // ------------------------------------------------------------------------
    {
        let quic_cfg = build_quic_server_config(cert_der.clone(), key_der.clone())
            .expect("quic server cfg");
        let acceptor =
            TlsAcceptor::from(build_server_tls_config(cert_der, key_der).expect("server tls"));
        let (endpoint, tcp_listener, port) = bind_dual_loopback_listeners(quic_cfg).await;

        let quic_task = tokio::spawn(async move {
            if let Ok(Some(inc)) =
                tokio::time::timeout(Duration::from_secs(3), endpoint.accept()).await
                && let Ok(conn) = inc.await
            {
                if let Ok((mut s, _r)) = conn.accept_bi().await {
                    let _ = write_native_message(
                        &mut s,
                        &NativeMessage::ServerHello(ServerHelloPayload {
                            version: 2,
                            host_name: String::new(),
                            nonce: [0x11u8; 32],
                            monitors: vec![],
                            active_monitor: 0,
                            width: 0,
                            height: 0,
                        }),
                    )
                    .await;
                }
                let _ = tokio::time::timeout(Duration::from_secs(1), conn.closed()).await;
            }
        });
        let tcp_task = tokio::spawn(async move {
            if let Ok(Ok((tcp, _))) =
                tokio::time::timeout(Duration::from_secs(3), tcp_listener.accept()).await
            {
                let _ = acceptor.accept(tcp).await;
            }
        });

        let wrong_pin = if fp_hex == "00".repeat(32) {
            "11".repeat(32)
        } else {
            "00".repeat(32)
        };
        let observer = SoakObserver::new();
        let mut cfg = soak_host_config(port, MobileTransportMode::Auto);
        cfg.pinned_cert_sha256 = Some(wrong_pin);
        let session = MobileDesktopSession::connect(cfg, observer.clone()).expect("start session");

        observer
            .wait_until(Duration::from_secs(4), |_obs, st| {
                st.states
                    .iter()
                    .any(|s| matches!(s, MobileSessionState::Disconnected { .. }))
            })
            .await;

        {
            let st = observer.state.lock().unwrap();
            assert!(
                st.last_ready.is_none(),
                "pin mismatch must never reach Ready"
            );
            assert!(
                st.states.iter().any(|s| matches!(
                    s,
                    MobileSessionState::Disconnected {
                        recoverable: false,
                        ..
                    }
                )),
                "pin mismatch must be non-recoverable: {:?}",
                st.states
            );
        }

        session.disconnect();
        let weak_session = Arc::downgrade(&session);
        let weak_observer = Arc::downgrade(&observer);
        drop(session);
        drop(observer);
        assert_weak_released(&weak_session, "pin-mismatch-session").await;
        assert_weak_released(&weak_observer, "pin-mismatch-observer").await;
        quic_task.abort();
        tcp_task.abort();
    }
}

#[tokio::test]
async fn soak_hardware_decode_stepdown_hevc_h264_tiles_and_rgba_recovery() {
    init_mobile_core();
    let dir = unique_temp_dir("decode-stepdown");
    let (cert_der, key_der, fp_hex) =
        load_or_generate_host_cert(&dir.0).expect("generate stepdown cert");
    let cert_sha = cert_sha256_bytes(&cert_der);
    let acceptor =
        TlsAcceptor::from(build_server_tls_config(cert_der, key_der).expect("server tls"));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();

    let (keyframe_count_tx, mut keyframe_count_rx) = tokio::sync::mpsc::unbounded_channel::<&'static str>();

    let server_task = tokio::spawn(async move {
        let (tcp, _) = listener.accept().await.unwrap();
        let mut tls = acceptor.accept(tcp).await.unwrap();
        perform_tcp_server_handshake(&mut tls, &cert_sha, "StepdownHost", 64, 48).await;

        // Stage 1: HEVC active + initial keyframe
        write_native_message(
            &mut tls,
            &NativeMessage::VideoCodecStatus(VideoCodecStatusPayload {
                active_codec: ActiveVideoCodec::Hevc,
                hardware_accelerated: true,
                h264_supported: true,
                hevc_supported: true,
                ..Default::default()
            }),
        )
        .await
        .unwrap();
        write_native_message(
            &mut tls,
            &NativeMessage::VideoFrame(NativeVideoFrame {
                monitor_index: 0,
                codec: ActiveVideoCodec::Hevc,
                width: 64,
                height: 48,
                seq: 1,
                is_keyframe: true,
                bitrate_kbps: 2000,
                data: sample_hevc_annex_b(),
            }),
        )
        .await
        .unwrap();

        let mut sent_h264 = false;
        let mut sent_tiles = false;
        while let Ok(msg) = read_native_message(&mut tls).await {
            match msg {
                NativeMessage::RequestKeyframe => {
                    let _ = keyframe_count_tx.send("idr");
                }
                NativeMessage::VideoCodecConfig(cfg) => match cfg.mode {
                    VideoCodecMode::H264 if !sent_h264 => {
                        sent_h264 = true;
                        let _ = keyframe_count_tx.send("cfg_h264");
                        write_native_message(
                            &mut tls,
                            &NativeMessage::VideoCodecStatus(VideoCodecStatusPayload {
                                active_codec: ActiveVideoCodec::H264,
                                hardware_accelerated: true,
                                h264_supported: true,
                                hevc_supported: true,
                                ..Default::default()
                            }),
                        )
                        .await
                        .unwrap();
                        write_native_message(
                            &mut tls,
                            &NativeMessage::VideoFrame(NativeVideoFrame {
                                monitor_index: 0,
                                codec: ActiveVideoCodec::H264,
                                width: 64,
                                height: 48,
                                seq: 2,
                                is_keyframe: true,
                                bitrate_kbps: 1500,
                                data: sample_h264_annex_b(),
                            }),
                        )
                        .await
                        .unwrap();
                    }
                    VideoCodecMode::Tiles if !sent_tiles => {
                        sent_tiles = true;
                        let _ = keyframe_count_tx.send("cfg_tiles");
                        write_native_message(
                            &mut tls,
                            &NativeMessage::VideoCodecStatus(VideoCodecStatusPayload {
                                active_codec: ActiveVideoCodec::Tiles,
                                hardware_accelerated: false,
                                h264_supported: true,
                                hevc_supported: true,
                                ..Default::default()
                            }),
                        )
                        .await
                        .unwrap();
                        // Stream 10 paced lossless LZ4 tile frames in Tiles mode (5 ms pacing matches
                        // bounded 4-slot DirectNativeEvent::Frame delivery); final pixel is [0x11, 0x22, 0x33, 0xFF].
                        for idx in 0u8..10u8 {
                            let r = if idx == 9 { 0x11 } else { 0x20 + idx };
                            let mut fb = vec![0u8; 64 * 48 * 4];
                            for px in fb.as_chunks_mut::<4>().0 {
                                px[0] = r;
                                px[1] = 0x22;
                                px[2] = 0x33;
                                px[3] = 0xFF;
                            }
                            let tile =
                                encode_dirty_tile_from_rgba(&fb, 64, 48, 0, 0, 64, 48, 0).unwrap();
                            write_native_message(
                                &mut tls,
                                &NativeMessage::FrameUpdate(NativeFrameUpdate {
                                    width: 64,
                                    height: 48,
                                    seq: 10 + u64::from(idx),
                                    monitor_index: 0,
                                    moves: vec![],
                                    tiles: vec![tile],
                                }),
                            )
                            .await
                            .unwrap();
                            tokio::time::sleep(Duration::from_millis(5)).await;
                        }
                    }
                    _ => {}
                },
                _ => {}
            }
        }
    });

    let observer = SoakObserver::new();
    let mut cfg = soak_host_config(port, MobileTransportMode::Tcp);
    cfg.width = 64;
    cfg.height = 48;
    cfg.pinned_cert_sha256 = Some(fp_hex);

    let session = MobileDesktopSession::connect(cfg, observer.clone()).expect("connect stepdown");

    observer
        .wait_until(Duration::from_secs(4), |obs, st| {
            st.codec_statuses
                .iter()
                .any(|c| c.active_codec == MobileActiveVideoCodec::Hevc)
                && obs.video_count.load(Ordering::Relaxed) >= 1
        })
        .await;

    // 1. HEVC decode failures: 1..4 request IDR; 5th steps down to H.264.
    for _ in 0..4 {
        assert_eq!(
            session.report_video_decode_error(0).unwrap(),
            MobileVideoCodecMode::Hevc
        );
    }
    assert_eq!(
        session.report_video_decode_error(0).unwrap(),
        MobileVideoCodecMode::H264
    );

    observer
        .wait_until(Duration::from_secs(4), |obs, st| {
            st.codec_statuses
                .iter()
                .any(|c| c.active_codec == MobileActiveVideoCodec::H264)
                && obs.video_count.load(Ordering::Relaxed) >= 2
        })
        .await;

    // Healthy H.264 frame resets consecutive error counter, then 5 errors step H.264 -> Tiles.
    session.report_video_decode_ok();
    for _ in 0..4 {
        assert_eq!(
            session.report_video_decode_error(0).unwrap(),
            MobileVideoCodecMode::H264
        );
    }
    assert_eq!(
        session.report_video_decode_error(0).unwrap(),
        MobileVideoCodecMode::Tiles
    );

    observer
        .wait_until(Duration::from_secs(5), |obs, st| {
            st.codec_statuses
                .iter()
                .any(|c| c.active_codec == MobileActiveVideoCodec::Tiles)
                && obs.rgba_count.load(Ordering::Acquire) >= 1
                && st.last_rgba_sample == Some([0x11, 0x22, 0x33, 0xFF])
        })
        .await;

    {
        let st = observer.state.lock().unwrap();
        assert_eq!(st.last_rgba_dims, Some((64, 48)));
        assert_eq!(st.last_rgba_sample, Some([0x11, 0x22, 0x33, 0xFF]));
    }

    // Verify server actually observed IDR requests and both codec step-down configs.
    let mut events = Vec::new();
    while let Ok(ev) = keyframe_count_rx.try_recv() {
        events.push(ev);
    }
    assert!(
        events.iter().filter(|&&e| e == "idr").count() >= 8,
        "expected >= 8 IDR requests across both step-downs, saw {events:?}"
    );
    assert!(events.contains(&"cfg_h264"), "events={events:?}");
    assert!(events.contains(&"cfg_tiles"), "events={events:?}");

    session.disconnect();
    let weak_session = Arc::downgrade(&session);
    let weak_observer = Arc::downgrade(&observer);
    drop(session);
    drop(observer);
    assert_weak_released(&weak_session, "stepdown-session").await;
    assert_weak_released(&weak_observer, "stepdown-observer").await;
    let _ = tokio::time::timeout(Duration::from_secs(2), server_task).await;
}

#[tokio::test]
async fn soak_high_frequency_media_and_reconnect_leak_check() {
    init_mobile_core();
    let dir = unique_temp_dir("media-burst");
    let (cert_der, key_der, fp_hex) =
        load_or_generate_host_cert(&dir.0).expect("generate burst cert");
    let cert_sha = cert_sha256_bytes(&cert_der);
    let acceptor =
        TlsAcceptor::from(build_server_tls_config(cert_der, key_der).expect("server tls"));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();

    const CYCLES: usize = 3;
    const VIDEO_PER_CYCLE: u64 = 200;
    const TILES_PER_CYCLE: u64 = 60;
    const CURSORS_PER_CYCLE: u64 = 30;
    const AUDIO_PER_CYCLE: u64 = 60;

    let hevc_payload = sample_hevc_annex_b();
    let tile_rgba = vec![0x5Au8; 16 * 16 * 4];
    let pre_encoded_tile =
        encode_dirty_tile_from_rgba(&tile_rgba, 16, 16, 0, 0, 16, 16, 0).unwrap();
    let mut opus_enc = NativeAudioEncoder::new().unwrap();
    let opus_payload = opus_enc
        .encode_frame(&vec![0.04f32; AUDIO_FRAME_INTERLEAVED_SAMPLES])
        .unwrap();

    let server_task = tokio::spawn(async move {
        for _cycle in 0..CYCLES {
            let (tcp, _) = listener.accept().await.unwrap();
            let mut tls = acceptor.accept(tcp).await.unwrap();
            perform_tcp_server_handshake(&mut tls, &cert_sha, "BurstHost", 128, 96).await;

            write_native_message(
                &mut tls,
                &NativeMessage::VideoCodecStatus(VideoCodecStatusPayload {
                    active_codec: ActiveVideoCodec::Hevc,
                    hardware_accelerated: true,
                    h264_supported: true,
                    hevc_supported: true,
                    ..Default::default()
                }),
            )
            .await
            .unwrap();

            // Interleave 200 video frames, 60 LZ4 tile overlays, 30 cursors, and 60 Opus packets.
            let mut seq = 1u64;
            for i in 0..VIDEO_PER_CYCLE {
                write_native_message(
                    &mut tls,
                    &NativeMessage::VideoFrame(NativeVideoFrame {
                        monitor_index: 0,
                        codec: ActiveVideoCodec::Hevc,
                        width: 128,
                        height: 96,
                        seq,
                        is_keyframe: i == 0 || i.is_multiple_of(50),
                        bitrate_kbps: 3000,
                        data: hevc_payload.clone(),
                    }),
                )
                .await
                .unwrap();
                seq += 1;

                if i < TILES_PER_CYCLE {
                    write_native_message(
                        &mut tls,
                        &NativeMessage::FrameUpdate(NativeFrameUpdate {
                            width: 128,
                            height: 96,
                            seq,
                            monitor_index: 0,
                            moves: vec![],
                            tiles: vec![pre_encoded_tile.clone()],
                        }),
                    )
                    .await
                    .unwrap();
                    seq += 1;
                }
                if i < CURSORS_PER_CYCLE {
                    let kind = if i.is_multiple_of(2) {
                        StandardCursorKind::Arrow
                    } else {
                        StandardCursorKind::IBeam
                    };
                    write_native_message(
                        &mut tls,
                        &NativeMessage::CursorShapeUpdate(NativeCursorShapeUpdate {
                            shape_id: i + 1,
                            visible: true,
                            standard: kind,
                            width: 0,
                            height: 0,
                            hotspot_x: 0,
                            hotspot_y: 0,
                            encoding: CursorBitmapEncoding::None,
                            payload: Vec::new(),
                        }),
                    )
                    .await
                    .unwrap();
                }
                if i < AUDIO_PER_CYCLE {
                    write_native_message(
                        &mut tls,
                        &NativeMessage::AudioFrame(NativeAudioFrame {
                            seq: (i as u32) + 1,
                            timestamp_ms: (i as u32) * 20,
                            codec: AudioCodec::Opus,
                            sample_rate: AUDIO_SAMPLE_RATE,
                            channels: 2,
                            payload: opus_payload.clone(),
                        }),
                    )
                    .await
                    .unwrap();
                }
            }

            // Drain client inputs cleanly until client disconnects this cycle.
            while read_native_message(&mut tls).await.is_ok() {}
        }
    });

    let mut total_video = 0u64;
    let mut total_tiles = 0u64;
    let mut total_audio = 0u64;

    for cycle in 0..CYCLES {
        let observer = SoakObserver::new();
        let mut cfg = soak_host_config(port, MobileTransportMode::Tcp);
        cfg.pinned_cert_sha256 = Some(fp_hex.clone());
        let session = MobileDesktopSession::connect(cfg, observer.clone()).expect("connect cycle");

        observer
            .wait_until(Duration::from_secs(4), |_obs, st| st.last_ready.is_some())
            .await;

        // Interleave interactive mobile inputs during the media burst.
        for step in 0..10i32 {
            assert!(session.send_relative_mouse(step, -step, 0, 0, 0));
            let _ = session.send_touch_event(
                0,
                vec![MobileTouchContact {
                    contact_id: 1,
                    phase: if step == 0 {
                        MobileTouchPhase::Down
                    } else if step == 9 {
                        MobileTouchPhase::Up
                    } else {
                        MobileTouchPhase::Move
                    },
                    flags: 0x03,
                    x: 20 + step * 4,
                    y: 20 + step * 2,
                    contact_width: 8,
                    contact_height: 8,
                    pressure: 512,
                }],
            );
            let _ = session.send_gamepad_event(MobileGamepadReport {
                slot: 0,
                connected: true,
                buttons: if step % 2 == 0 { 0x1000 } else { 0 },
                left_trigger: 0,
                right_trigger: (step as u8) * 20,
                thumb_lx: step as i16 * 1000,
                thumb_ly: 0,
                thumb_rx: 0,
                thumb_ry: 0,
                seq: (step as u16) + 1,
            });
        }

        // Video and tile-overlay channels are non-dropping; cursor uses watch (coalesced);
        // audio uses bounded 32-slot channel (may coalesce under saturation, so assert high delivery).
        observer
            .wait_until(Duration::from_secs(5), |obs, _st| {
                obs.video_count.load(Ordering::Relaxed) >= VIDEO_PER_CYCLE
                    && obs.tile_count.load(Ordering::Relaxed) >= TILES_PER_CYCLE
                    && obs.cursor_count.load(Ordering::Relaxed) >= 1
                    && obs.audio_count.load(Ordering::Relaxed) >= 1
            })
            .await;

        assert_eq!(observer.video_count.load(Ordering::Relaxed), VIDEO_PER_CYCLE);
        assert_eq!(observer.tile_count.load(Ordering::Relaxed), TILES_PER_CYCLE);
        assert!(observer.annex_b_checked.load(Ordering::Relaxed) >= 8);
        assert!(observer.opus_checked.load(Ordering::Relaxed) >= 1);
        assert!(
            observer.state.lock().unwrap().errors.is_empty(),
            "cycle {cycle} saw unexpected errors: {:?}",
            observer.state.lock().unwrap().errors
        );

        total_video += observer.video_count.load(Ordering::Relaxed);
        total_tiles += observer.tile_count.load(Ordering::Relaxed);
        total_audio += observer.audio_count.load(Ordering::Relaxed);

        session.disconnect();
        let weak_session = Arc::downgrade(&session);
        let weak_observer = Arc::downgrade(&observer);
        drop(session);
        drop(observer);

        assert_weak_released(&weak_session, &format!("burst-session-{cycle}")).await;
        assert_weak_released(&weak_observer, &format!("burst-observer-{cycle}")).await;
    }

    assert_eq!(total_video, VIDEO_PER_CYCLE * (CYCLES as u64));
    assert_eq!(total_tiles, TILES_PER_CYCLE * (CYCLES as u64));
    assert!(total_audio >= CYCLES as u64);

    let _ = tokio::time::timeout(Duration::from_secs(2), server_task).await;
}

#[tokio::test]
async fn soak_auto_reconnect_network_handoff_wakeup() {
    init_mobile_core();
    let dir = unique_temp_dir("reconnect-handoff");
    let (cert_der, key_der, fp_hex) =
        load_or_generate_host_cert(&dir.0).expect("generate reconnect cert");
    let cert_sha = cert_sha256_bytes(&cert_der);
    let acceptor =
        TlsAcceptor::from(build_server_tls_config(cert_der, key_der).expect("server tls"));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();

    let (drop_first_tx, drop_first_rx) = tokio::sync::oneshot::channel::<()>();

    let server_task = tokio::spawn(async move {
        // Connection #1: reach Ready, send initial frame, then drop TCP on trigger.
        {
            let (tcp, _) = listener.accept().await.unwrap();
            let mut tls = acceptor.accept(tcp).await.unwrap();
            perform_tcp_server_handshake(&mut tls, &cert_sha, "HandoffHost", 128, 96).await;
            write_native_message(
                &mut tls,
                &NativeMessage::VideoCodecStatus(VideoCodecStatusPayload {
                    active_codec: ActiveVideoCodec::H264,
                    hardware_accelerated: true,
                    h264_supported: true,
                    ..Default::default()
                }),
            )
            .await
            .unwrap();
            write_native_message(
                &mut tls,
                &NativeMessage::VideoFrame(NativeVideoFrame {
                    monitor_index: 0,
                    codec: ActiveVideoCodec::H264,
                    width: 128,
                    height: 96,
                    seq: 1,
                    is_keyframe: true,
                    bitrate_kbps: 2000,
                    data: sample_h264_annex_b(),
                }),
            )
            .await
            .unwrap();
            let _ = drop_first_rx.await;
            // Dropping `tls` simulates abrupt Wi-Fi -> 5G socket drop.
        }

        // Connection #2: accept resumed reconnect and deliver a fresh video frame.
        {
            let (tcp, _) = listener.accept().await.unwrap();
            let mut tls = acceptor.accept(tcp).await.unwrap();
            perform_tcp_server_handshake(&mut tls, &cert_sha, "HandoffHost", 128, 96).await;
            write_native_message(
                &mut tls,
                &NativeMessage::VideoCodecStatus(VideoCodecStatusPayload {
                    active_codec: ActiveVideoCodec::H264,
                    hardware_accelerated: true,
                    h264_supported: true,
                    ..Default::default()
                }),
            )
            .await
            .unwrap();
            write_native_message(
                &mut tls,
                &NativeMessage::VideoFrame(NativeVideoFrame {
                    monitor_index: 0,
                    codec: ActiveVideoCodec::H264,
                    width: 128,
                    height: 96,
                    seq: 2,
                    is_keyframe: true,
                    bitrate_kbps: 2000,
                    data: sample_h264_annex_b(),
                }),
            )
            .await
            .unwrap();
            while read_native_message(&mut tls).await.is_ok() {}
        }
    });

    let observer = SoakObserver::new();
    let mut cfg = soak_host_config(port, MobileTransportMode::Tcp);
    cfg.auto_reconnect = true;
    cfg.pinned_cert_sha256 = Some(fp_hex);

    let session = MobileDesktopSession::connect(cfg, observer.clone()).expect("connect handoff");

    observer
        .wait_until(Duration::from_secs(4), |obs, _st| {
            obs.ready_count.load(Ordering::Relaxed) >= 1
                && obs.video_count.load(Ordering::Relaxed) >= 1
        })
        .await;

    // Drop connection #1 and wait for Reconnecting backoff state.
    let _ = drop_first_tx.send(());
    observer
        .wait_until(Duration::from_secs(4), |_obs, st| {
            st.states
                .iter()
                .any(|s| matches!(s, MobileSessionState::Reconnecting { .. }))
        })
        .await;

    // Signal mobile network change -> must wake backoff and reconnect promptly (< 2 s).
    let wake_start = Instant::now();
    session.set_network_changed();

    observer
        .wait_until(Duration::from_secs(2), |obs, _st| {
            obs.ready_count.load(Ordering::Relaxed) >= 2
                && obs.video_count.load(Ordering::Relaxed) >= 2
        })
        .await;
    assert!(
        wake_start.elapsed() < Duration::from_secs(2),
        "network handoff wakeup took too long: {:?}",
        wake_start.elapsed()
    );

    session.disconnect();
    let weak_session = Arc::downgrade(&session);
    let weak_observer = Arc::downgrade(&observer);
    drop(session);
    drop(observer);
    assert_weak_released(&weak_session, "handoff-session").await;
    assert_weak_released(&weak_observer, "handoff-observer").await;
    let _ = tokio::time::timeout(Duration::from_secs(2), server_task).await;
}
