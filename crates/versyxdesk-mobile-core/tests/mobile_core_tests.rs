use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::Notify;
use tokio_rustls::TlsAcceptor;
use versyxdesk_core::companion::CompanionDisconnectReason;
use versyxdesk_core::desktop::audio::{
    AUDIO_FRAME_INTERLEAVED_SAMPLES, AUDIO_SAMPLE_RATE, NativeAudioEncoder,
};
use versyxdesk_core::desktop::direct_vnc::vnc_auth_encrypt_challenge;
use versyxdesk_core::desktop::native_proto::{
    ActiveVideoCodec, AudioCodec, AuthResultPayload, CursorBitmapEncoding, GamepadDriverState,
    GamepadStatusKind, GamepadStatusPayload, NativeAudioFrame, NativeCursorShapeUpdate,
    NativeFrameUpdate, NativeMessage, NativeVideoFrame, ServerHelloPayload, StandardCursorKind,
    VideoCodecStatusPayload, build_server_tls_config, cert_sha256_bytes, compute_server_auth_hmac,
    encode_dirty_tile_from_rgba, load_or_generate_host_cert, read_native_message,
    read_native_message_with_limit, verify_client_auth_hmac, write_native_message,
};
use versyxdesk_core::desktop::quic_transport::{
    QuicLaneId, build_quic_server_config, encode_audio_datagram, read_lane_header,
    write_lane_header,
};
use versyxdesk_core::server::companion::{CompanionConfigHandle, start_companion_bridge_server};
use versyxdesk_core::store::backup::{BackupExportOptions, export_backup_bytes};
use versyxdesk_core::store::config::{ConfigStore, UpsertHostInput};
use versyxdesk_core::types::{HostProtocol, SshAuthMethod, SshTunnelConfig};
use versyxdesk_mobile_core::{
    MobileActiveTransport, MobileActiveVideoCodec, MobileAnnotationStatus, MobileAudioPacket,
    MobileAudioStatus, MobileBackupPreview, MobileCompanionClient, MobileCompanionConfig,
    MobileCompanionObserver, MobileCompanionPairingUri, MobileCursorShape, MobileDesktopSession,
    MobileDisplayModeResponse, MobileError, MobileFileTransferAck, MobileGamepadReport,
    MobileGamepadStatus, MobileGamepadStatusKind, MobileHdrToneMap, MobileHostConfig, MobileKeyValueArg, MobileMonitorInfo,
    MobileOpusDecoder, MobilePairingUri, MobilePrivacyCurtainStatus, MobileProtocol,
    MobileRdpSecurity, MobileRgbaFrame, MobileSessionCapabilities, MobileSessionObserver,
    MobileSessionState, MobileShellEvent, MobileSshAuthMethod, MobileSshTunnelConfig,
    MobileSupportChatMessage, MobileTelemetry, MobileTerminalEmulator, MobileTileOverlay,
    MobileTokenRole, MobileTouchContact, MobileTouchPhase, MobileTransportMode, MobileVersyxUri,
    MobileVideoCodecConfig, MobileVideoCodecMode, MobileVideoCodecStatus, MobileVideoFrame,
    decrypt_backup_preview, encode_terminal_keystroke, i18n_resolve_os_locale,
    i18n_supported_locales, i18n_system_default_label, i18n_t, i18n_t_fmt, i18n_t_plural,
    init_mobile_core, mobile_core_version, normalize_cert_fingerprint, parse_companion_pairing_uri,
    parse_host_pairing_uri, parse_versyx_uri, send_wake_on_lan,
};

struct TempDirGuard(std::path::PathBuf);
impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn unique_temp_dir(tag: &str) -> TempDirGuard {
    let dir = std::env::temp_dir().join(format!(
        "versyxdesk-mobile-core-test-{tag}-{}-{}",
        std::process::id(),
        rand::random::<u64>()
    ));
    let _ = std::fs::create_dir_all(&dir);
    TempDirGuard(dir)
}

#[derive(Default)]
struct RecordingSessionState {
    states: Vec<MobileSessionState>,
    ready: Option<MobileSessionCapabilities>,
    video_frames: Vec<MobileVideoFrame>,
    tile_overlays: Vec<MobileTileOverlay>,
    rgba_frames: Vec<MobileRgbaFrame>,
    cursors: Vec<MobileCursorShape>,
    audio_packets: Vec<MobileAudioPacket>,
    gamepad_statuses: Vec<MobileGamepadStatus>,
    codec_statuses: Vec<MobileVideoCodecStatus>,
    errors: Vec<String>,
}

struct RecordingSessionObserver {
    state: Mutex<RecordingSessionState>,
    notify: Notify,
}

impl RecordingSessionObserver {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(RecordingSessionState::default()),
            notify: Notify::new(),
        })
    }

    async fn wait_for<F>(&self, timeout: Duration, mut pred: F)
    where
        F: FnMut(&RecordingSessionState) -> bool,
    {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            {
                let guard = self.state.lock().unwrap();
                if pred(&guard) {
                    return;
                }
            }
            let now = tokio::time::Instant::now();
            if now >= deadline {
                let guard = self.state.lock().unwrap();
                panic!(
                    "Timed out waiting for session observer condition. states={:?} errors={:?} video={} tiles={} rgba={} audio={} cursors={} gamepad={}",
                    guard.states,
                    guard.errors,
                    guard.video_frames.len(),
                    guard.tile_overlays.len(),
                    guard.rgba_frames.len(),
                    guard.audio_packets.len(),
                    guard.cursors.len(),
                    guard.gamepad_statuses.len(),
                );
            }
            let _ = tokio::time::timeout(deadline - now, self.notify.notified()).await;
        }
    }
}

impl MobileSessionObserver for RecordingSessionObserver {
    fn on_state_changed(&self, state: MobileSessionState) {
        self.state.lock().unwrap().states.push(state);
        self.notify.notify_waiters();
    }
    fn on_ready(&self, caps: MobileSessionCapabilities) {
        self.state.lock().unwrap().ready = Some(caps);
        self.notify.notify_waiters();
    }
    fn on_video_frame(&self, frame: MobileVideoFrame) {
        self.state.lock().unwrap().video_frames.push(frame);
        self.notify.notify_waiters();
    }
    fn on_tile_overlay(&self, overlay: MobileTileOverlay) {
        self.state.lock().unwrap().tile_overlays.push(overlay);
        self.notify.notify_waiters();
    }
    fn on_rgba_frame(&self, frame: MobileRgbaFrame) {
        self.state.lock().unwrap().rgba_frames.push(frame);
        self.notify.notify_waiters();
    }
    fn on_cursor_shape(&self, cursor: MobileCursorShape) {
        self.state.lock().unwrap().cursors.push(cursor);
        self.notify.notify_waiters();
    }
    fn on_audio_packet(&self, packet: MobileAudioPacket) {
        self.state.lock().unwrap().audio_packets.push(packet);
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
    fn on_gamepad_status(&self, status: MobileGamepadStatus) {
        self.state.lock().unwrap().gamepad_statuses.push(status);
        self.notify.notify_waiters();
    }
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

fn default_mobile_host(protocol: MobileProtocol, port: u16) -> MobileHostConfig {
    MobileHostConfig {
        protocol,
        hostname: "127.0.0.1".into(),
        port,
        name: Some("Loopback QA".into()),
        username: None,
        password: Some("VXD-DEMO-MOBILE-TOKEN".into()),
        domain: None,
        rdp_security: MobileRdpSecurity::Any,
        ignore_cert: false,
        pinned_cert_sha256: None,
        transport_mode: MobileTransportMode::Tcp,
        width: 1280,
        height: 720,
        dpi: 96,
        enable_audio: true,
        ssh_tunnel: None,
        client_name: Some("VersyxDesk iOS QA".into()),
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

#[test]
fn mobile_core_init_version_and_redacted_debug_hygiene() {
    let ver = init_mobile_core();
    assert!(!ver.is_empty());
    assert_eq!(ver, mobile_core_version());

    let ssh = MobileSshTunnelConfig {
        enabled: true,
        jump_host: "198.51.100.10".into(),
        jump_port: 22,
        username: "ops".into(),
        auth_method: MobileSshAuthMethod::PrivateKey,
        private_key_pem: Some("DEMO-SECRET-PEM-DATA".into()),
        key_passphrase: Some("DEMO-SECRET-PASSPHRASE".into()),
        password: Some("DEMO-SECRET-SSH-PW".into()),
        pinned_host_key_sha256: Some("SHA256:demo".into()),
        use_known_hosts: false,
    };
    let ssh_dbg = format!("{ssh:?}");
    assert!(!ssh_dbg.contains("DEMO-SECRET-PEM-DATA"));
    assert!(!ssh_dbg.contains("DEMO-SECRET-PASSPHRASE"));
    assert!(!ssh_dbg.contains("DEMO-SECRET-SSH-PW"));
    assert!(ssh_dbg.contains("[REDACTED]"));

    let mut host = default_mobile_host(MobileProtocol::Native, 4685);
    host.password = Some("VXD-DEMO-SECRET-HOST-PW".into());
    host.ssh_tunnel = Some(ssh);
    let host_dbg = format!("{host:?}");
    assert!(!host_dbg.contains("VXD-DEMO-SECRET-HOST-PW"));
    assert!(host_dbg.contains("[REDACTED]"));

    // Oversized PEM (> 1 MiB) rejected upfront
    let mut bad_host = default_mobile_host(MobileProtocol::Native, 4685);
    bad_host.ssh_tunnel = Some(MobileSshTunnelConfig {
        enabled: true,
        jump_host: "198.51.100.10".into(),
        jump_port: 22,
        username: "ops".into(),
        auth_method: MobileSshAuthMethod::PrivateKey,
        private_key_pem: Some("A".repeat(1024 * 1024 + 1)),
        key_passphrase: None,
        password: None,
        pinned_host_key_sha256: None,
        use_known_hosts: false,
    });
    assert!(matches!(
        bad_host.to_core_host_config(),
        Err(MobileError::InvalidArgument { .. })
    ));

    let pair_dbg = format!(
        "{:?}",
        MobilePairingUri {
            host: "192.0.2.10".into(),
            port: 4685,
            name: Some("Lab".into()),
            token: Some("VXD-DEMO-PAIR-SECRET".into()),
            fingerprint: None,
            role: Some(MobileTokenRole::Owner),
            expires_at_unix: None,
        }
    );
    assert!(!pair_dbg.contains("VXD-DEMO-PAIR-SECRET"));

    let comp_uri_dbg = format!(
        "{:?}",
        MobileCompanionPairingUri {
            host: "192.0.2.10".into(),
            port: 4686,
            fingerprint: "aa".repeat(32),
            token: "VXDC-DEMO-SECRET-9999".into(),
            name: Some("Studio".into()),
            device: Some("iPhone 16 Pro".into()),
            version: 1,
            tunnel_ssh: false,
        }
    );
    assert!(!comp_uri_dbg.contains("VXDC-DEMO-SECRET-9999"));

    let comp_cfg_dbg = format!(
        "{:?}",
        MobileCompanionConfig {
            host: "192.0.2.10".into(),
            port: 4686,
            pinned_cert_sha256: "aa".repeat(32),
            device_token: "VXDC-DEMO-CFG-SECRET".into(),
            device_name: Some("Pixel 9".into()),
            ssh_tunnel: None,
        }
    );
    assert!(!comp_cfg_dbg.contains("VXDC-DEMO-CFG-SECRET"));

    let backup_dbg = format!(
        "{:?}",
        MobileBackupPreview {
            created_at: "2026-01-01T00:00:00Z".into(),
            app_version: "0.2.0".into(),
            hosts_count: 1,
            hosts_with_secrets: 1,
            playbooks_count: 0,
            includes_host_secrets: true,
            host_names: vec!["Studio".into()],
            hosts_json: r#"[{"password":"SUPER-SECRET-BACKUP-PW"}]"#.into(),
        }
    );
    assert!(!backup_dbg.contains("SUPER-SECRET-BACKUP-PW"));
    assert!(backup_dbg.contains("[REDACTED]"));
}

#[test]
fn mobile_uri_parsers_fingerprint_and_wol_validation() {
    let fp = "a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f90";
    assert_eq!(
        normalize_cert_fingerprint("A1:B2:C3:D4:E5:F6:07:18:29:3A:4B:5C:6D:7E:8F:90:A1:B2:C3:D4:E5:F6:07:18:29:3A:4B:5C:6D:7E:8F:90".into()).unwrap(),
        fp
    );
    assert!(normalize_cert_fingerprint("not-hex".into()).is_err());

    let host_uri = format!(
        "versyxdesk://pair?host=192.0.2.15&port=4685&name=Studio&token=VXD-DEMO-1234&fp={fp}&role=support_guest&exp=1999999999"
    );
    match parse_versyx_uri(host_uri.clone()).unwrap() {
        MobileVersyxUri::Host { uri } => {
            assert_eq!(uri.host, "192.0.2.15");
            assert_eq!(uri.port, 4685);
            assert_eq!(uri.name.as_deref(), Some("Studio"));
            assert_eq!(uri.token.as_deref(), Some("VXD-DEMO-1234"));
            assert_eq!(uri.fingerprint.as_deref(), Some(fp));
            assert_eq!(uri.role, Some(MobileTokenRole::SupportGuest));
            assert_eq!(uri.expires_at_unix, Some(1_999_999_999));
        }
        other => panic!("expected Host URI, got {other:?}"),
    }
    assert_eq!(parse_host_pairing_uri(host_uri).unwrap().port, 4685);

    let comp_uri = format!(
        "versyxdesk://companion?host=198.51.100.7&port=4686&fp={fp}&token=VXDC-DEMO-ABCD&name=Desktop&device=iPhone&v=1&tunnel=ssh"
    );
    match parse_versyx_uri(comp_uri.clone()).unwrap() {
        MobileVersyxUri::Companion { uri } => {
            assert_eq!(uri.host, "198.51.100.7");
            assert_eq!(uri.port, 4686);
            assert_eq!(uri.fingerprint, fp);
            assert_eq!(uri.token, "VXDC-DEMO-ABCD");
            assert_eq!(uri.name.as_deref(), Some("Desktop"));
            assert_eq!(uri.device.as_deref(), Some("iPhone"));
            assert_eq!(uri.version, 1);
            assert!(uri.tunnel_ssh);
        }
        other => panic!("expected Companion URI, got {other:?}"),
    }
    assert!(parse_companion_pairing_uri(comp_uri).unwrap().tunnel_ssh);

    // WoL rejects malformed MACs and invalid broadcast overrides cleanly
    assert!(send_wake_on_lan("invalid-mac".into(), None).is_err());
    assert!(send_wake_on_lan("AA:BB:CC:DD:EE:FF".into(), Some("not-an-ip".into())).is_err());
}

#[test]
fn mobile_i18n_12_locales_picker_matrix_fmt_and_plurals() {
    let locales_en = i18n_supported_locales("en".into());
    assert_eq!(locales_en.len(), 12);
    let de_in_en = locales_en.iter().find(|l| l.bcp47 == "de").unwrap();
    assert_eq!(de_in_en.picker_label, "Deutsch (German)");
    let en_in_en = locales_en.iter().find(|l| l.bcp47 == "en").unwrap();
    assert_eq!(en_in_en.picker_label, "English");

    let locales_ja = i18n_supported_locales("ja".into());
    let ja_in_ja = locales_ja.iter().find(|l| l.bcp47 == "ja").unwrap();
    assert_eq!(ja_in_ja.picker_label, "日本語");

    assert_eq!(i18n_resolve_os_locale("de-AT".into()), "de");
    assert_eq!(i18n_resolve_os_locale("zh-Hans-CN".into()), "zh-CN");
    assert_eq!(i18n_resolve_os_locale("zh-Hant-TW".into()), "en");
    assert_eq!(i18n_resolve_os_locale("pt_BR.UTF-8".into()), "pt-BR");

    let sys_label = i18n_system_default_label("en".into(), "fr-CA".into());
    assert!(sys_label.contains("French"), "got: {sys_label}");

    assert_eq!(
        i18n_t("en".into(), "host.card.qr.title".into()).unwrap(),
        "Pair with QR Code"
    );
    assert_eq!(
        i18n_t("ja".into(), "modal.vault.tab.companion".into()).unwrap(),
        "モバイルコンパニオン"
    );
    assert!(i18n_t("en".into(), "does.not.exist".into()).is_err());

    let fmt_str = i18n_t_fmt(
        "en".into(),
        "modal.companion.devices.title".into(),
        vec![
            MobileKeyValueArg {
                key: "count".into(),
                value: "2".into(),
            },
            MobileKeyValueArg {
                key: "max".into(),
                value: "16".into(),
            },
        ],
    )
    .unwrap();
    assert_eq!(fmt_str, "Paired Mobile Devices (2/16)");

    // CLDR plurals: English 2-form, Russian 4-form Slavic, Japanese 1-form
    assert_eq!(
        i18n_t_plural("en".into(), "host.card.settings.gamepad_active".into(), 1, vec![]).unwrap(),
        "1 active controller"
    );
    assert_eq!(
        i18n_t_plural("en".into(), "host.card.settings.gamepad_active".into(), 3, vec![]).unwrap(),
        "3 active controllers"
    );
    let ru1 = i18n_t_plural("ru".into(), "topbar.security.companion_active".into(), 1, vec![]).unwrap();
    let ru2 = i18n_t_plural("ru".into(), "topbar.security.companion_active".into(), 2, vec![]).unwrap();
    let ru5 = i18n_t_plural("ru".into(), "topbar.security.companion_active".into(), 5, vec![]).unwrap();
    assert_ne!(ru1, ru2);
    assert_ne!(ru2, ru5);
    assert_ne!(ru1, ru5);

    let ja2 = i18n_t_plural("ja".into(), "topbar.security.companion_active".into(), 2, vec![]).unwrap();
    assert!(ja2.contains('2'));
}

#[test]
fn mobile_opus_decoder_roundtrip_and_plc() {
    let mut enc = NativeAudioEncoder::new().expect("create opus encoder");
    let dec = MobileOpusDecoder::new().expect("create mobile opus decoder");
    assert_eq!(dec.sample_rate(), AUDIO_SAMPLE_RATE);
    assert_eq!(dec.channels(), 2);

    let mut pcm = vec![0.0f32; AUDIO_FRAME_INTERLEAVED_SAMPLES];
    for i in 0..(AUDIO_FRAME_INTERLEAVED_SAMPLES / 2) {
        let t = (i as f32) / (AUDIO_SAMPLE_RATE as f32);
        let sample = (2.0 * std::f32::consts::PI * 440.0 * t).sin() * 0.4;
        pcm[i * 2] = sample;
        pcm[i * 2 + 1] = sample;
    }

    // Warm up encoder/decoder across 3 frames
    let mut last_decoded = Vec::new();
    for _ in 0..3 {
        let packet = enc.encode_frame(&pcm).expect("encode opus");
        last_decoded = dec.decode_frame(packet).expect("decode opus");
    }
    assert_eq!(last_decoded.len(), AUDIO_FRAME_INTERLEAVED_SAMPLES);
    let peak = last_decoded.iter().map(|s| s.abs()).fold(0.0f32, f32::max);
    assert!(peak > 0.05, "decoded sine peak too low: {peak}");

    let plc = dec.decode_plc().expect("decode plc");
    assert_eq!(plc.len(), AUDIO_FRAME_INTERLEAVED_SAMPLES);
    assert!(plc.iter().all(|s| s.is_finite()));
    dec.reset().expect("reset decoder");
}

#[test]
fn mobile_terminal_emulator_sgr_utf8_and_keystrokes() {
    let term = MobileTerminalEmulator::new(80, 24);
    assert_eq!(term.cols(), 80);
    assert_eq!(term.rows(), 24);

    // Split multi-byte UTF-8 ("日" = E6 97 A5) across feed_bytes calls + OSC title + bold green SGR
    term.feed_bytes(b"\x1b]0;PowerShell Mobile\x07\x1b[1;32mHello \xe6".to_vec());
    term.feed_bytes(b"\x97\xa5\x1b[0m\r\nSecond line".to_vec());

    let snap = term.snapshot(0);
    assert_eq!(snap.title.as_deref(), Some("PowerShell Mobile"));
    assert!(snap.visible_rows[0].text.contains("Hello 日"));
    assert!(snap.visible_rows[0].runs.iter().any(|r| r.bold && r.fg_rgb == 0x4ADE80));
    assert!(snap.visible_rows[1].text.contains("Second line"));

    let plain = term.extract_plain_text(24);
    assert!(plain.contains("Hello 日"));
    assert!(plain.contains("Second line"));

    assert_eq!(
        encode_terminal_keystroke("c".into(), None, true, false, false),
        Some(vec![0x03])
    );
    assert_eq!(
        encode_terminal_keystroke("Enter".into(), None, false, false, false),
        Some(vec![b'\r'])
    );
    assert_eq!(
        encode_terminal_keystroke("Up".into(), None, false, false, false),
        Some(b"\x1b[A".to_vec())
    );

    term.resize(100, 30);
    assert_eq!(term.cols(), 100);
    assert_eq!(term.rows(), 30);
    term.clear_all();
    assert!(!term.extract_plain_text(10).contains("Second line"));
}

#[test]
fn mobile_backup_decrypt_preview_roundtrip_and_wrong_passphrase() {
    let dir = unique_temp_dir("backup");
    let store = ConfigStore::new_at(dir.0.clone());
    let demo_pem = "-----BEGIN OPENSSH PRIVATE KEY-----\nDEMO-MOBILE-BACKUP-PEM\n-----END OPENSSH PRIVATE KEY-----";
    store.upsert_host(UpsertHostInput {
        id: Some("mobile-target-1".into()),
        name: "Workstation Studio".into(),
        protocol: Some(HostProtocol::Native),
        hostname: "192.0.2.88".into(),
        port: Some(4685),
        password: Some("VXD-DEMO-BACKUP-TOKEN".into()),
        ssh_tunnel: Some(SshTunnelConfig {
            enabled: true,
            jump_host: "198.51.100.44".into(),
            jump_port: 22,
            username: "ops".into(),
            auth_method: SshAuthMethod::PrivateKey,
            private_key_path: None,
            private_key_pem: Some(demo_pem.into()),
            key_passphrase: None,
            password: None,
            pinned_host_key_sha256: None,
            use_known_hosts: false,
        }),
        ..Default::default()
    });

    let bytes = export_backup_bytes(
        &store,
        &BackupExportOptions {
            include_host_secrets: true,
            include_ai_providers: false,
            include_playbooks: false,
            include_preferences: false,
        },
        "BackupPassphrase!2026",
    )
    .expect("export backup");

    let preview = decrypt_backup_preview(bytes.clone(), "BackupPassphrase!2026".into())
        .expect("decrypt backup preview");
    assert!(preview.hosts_count >= 1);
    assert!(preview.hosts_with_secrets >= 1);
    assert!(preview.includes_host_secrets);
    assert!(preview.host_names.iter().any(|n| n == "Workstation Studio"));
    assert!(preview.hosts_json.contains("DEMO-MOBILE-BACKUP-PEM"));

    let bad = decrypt_backup_preview(bytes, "WrongPassphrase!9999".into());
    assert!(matches!(bad, Err(MobileError::Backup { .. })));
}

#[tokio::test]
async fn mobile_desktop_session_native_v2_tcp_video_tiles_opus_inputs_and_recovery() {
    init_mobile_core();
    let dir = unique_temp_dir("native-tcp");
    let (cert_der, key_der, fp_hex) =
        load_or_generate_host_cert(&dir.0).expect("generate loopback host cert");
    let cert_sha = cert_sha256_bytes(&cert_der);
    let acceptor = TlsAcceptor::from(
        build_server_tls_config(cert_der, key_der).expect("build server tls"),
    );
    let secret = "VXD-DEMO-MOBILE-TOKEN";

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();

    let (received_tx, mut received_rx) = tokio::sync::mpsc::unbounded_channel::<String>();

    let server_task = tokio::spawn(async move {
        let (tcp, _) = listener.accept().await.unwrap();
        let mut tls = acceptor.accept(tcp).await.unwrap();
        let server_nonce = [0x5Au8; 32];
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
        assert_eq!(auth.client_name, "VersyxDesk iOS QA");
        assert!(auth.video_h264_capable && auth.video_hevc_capable);
        assert!(auth.touch_input_capable && auth.gamepad_capable && auth.mobile_abr_capable);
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
                host_name: "MobileLab".into(),
                width: 1280,
                height: 720,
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
                support_chat_supported: true,
                support_chat_allowed: true,
                ..Default::default()
            }),
        )
        .await
        .unwrap();

        // 1. VideoCodecStatus -> HEVC active
        write_native_message(
            &mut tls,
            &NativeMessage::VideoCodecStatus(VideoCodecStatusPayload {
                active_codec: ActiveVideoCodec::Hevc,
                hardware_accelerated: true,
                encoder_name: Some("Mock HEVC".into()),
                target_bitrate_kbps: 3000,
                lossless_text_refinement: true,
                h264_supported: true,
                hevc_supported: true,
                min_bitrate_kbps: 300,
                effective_fps: 30,
                low_bandwidth_profile: true,
                ..Default::default()
            }),
        )
        .await
        .unwrap();

        // 2. Raw Annex-B HEVC keyframe (0x44)
        write_native_message(
            &mut tls,
            &NativeMessage::VideoFrame(NativeVideoFrame {
                monitor_index: 0,
                codec: ActiveVideoCodec::Hevc,
                width: 1280,
                height: 720,
                seq: 1,
                is_keyframe: true,
                bitrate_kbps: 3000,
                data: vec![0, 0, 0, 1, 0x40, 0x01, 0xAA, 0xBB],
            }),
        )
        .await
        .unwrap();

        // 3. Active-video lossless tile overlay (0x10)
        let tile_rgba = vec![0x33u8; 4 * 4 * 4];
        let tile = encode_dirty_tile_from_rgba(&tile_rgba, 4, 4, 0, 0, 4, 4, 0).unwrap();
        write_native_message(
            &mut tls,
            &NativeMessage::FrameUpdate(NativeFrameUpdate {
                width: 1280,
                height: 720,
                seq: 2,
                monitor_index: 0,
                moves: vec![],
                tiles: vec![tile],
            }),
        )
        .await
        .unwrap();

        // 4. Opus audio packet (0x15)
        let mut opus_enc = NativeAudioEncoder::new().unwrap();
        let silence = vec![0.05f32; AUDIO_FRAME_INTERLEAVED_SAMPLES];
        let opus_bytes = opus_enc.encode_frame(&silence).unwrap();
        write_native_message(
            &mut tls,
            &NativeMessage::AudioFrame(NativeAudioFrame {
                seq: 7,
                timestamp_ms: 0,
                codec: AudioCodec::Opus,
                sample_rate: AUDIO_SAMPLE_RATE,
                channels: 2,
                payload: opus_bytes,
            }),
        )
        .await
        .unwrap();

        // 5. Cursor shape update (0x1C)
        write_native_message(
            &mut tls,
            &NativeMessage::CursorShapeUpdate(NativeCursorShapeUpdate {
                shape_id: 99,
                visible: true,
                standard: StandardCursorKind::PointingHand,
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

        // 6a. Non-Rumble GamepadStatus (SlotState — must be delivered exactly 1x, never duplicated)
        write_native_message(
            &mut tls,
            &NativeMessage::GamepadStatus(GamepadStatusPayload {
                kind: GamepadStatusKind::SlotState,
                allowed: true,
                driver_state: GamepadDriverState::Ready,
                slot: Some(0),
                connected: true,
                active_slots_mask: 1,
                led_number: Some(0),
                large_motor: 0,
                small_motor: 0,
                code: None,
                message: None,
            }),
        )
        .await
        .unwrap();

        // 6b. Gamepad rumble (0x4C — delivered exclusively via dedicated gamepad_status_sink)
        write_native_message(
            &mut tls,
            &NativeMessage::GamepadStatus(GamepadStatusPayload {
                kind: GamepadStatusKind::Rumble,
                allowed: true,
                driver_state: GamepadDriverState::Ready,
                slot: Some(0),
                connected: true,
                active_slots_mask: 1,
                led_number: Some(0),
                large_motor: 180,
                small_motor: 90,
                code: None,
                message: None,
            }),
        )
        .await
        .unwrap();

        // Read client outbound messages until disconnect
        while let Ok(msg) = read_native_message(&mut tls).await {
            match msg {
                NativeMessage::TouchEvent(t) => {
                    let _ = received_tx.send(format!("touch:{}", t.contacts.len()));
                }
                NativeMessage::GamepadEvent(g) => {
                    let _ = received_tx.send(format!("gamepad:{}:{}", g.slot, g.buttons));
                }
                NativeMessage::RelativeMouseEvent { dx, dy, .. } => {
                    let _ = received_tx.send(format!("relmouse:{dx},{dy}"));
                }
                NativeMessage::RequestKeyframe => {
                    let _ = received_tx.send("keyframe".into());
                }
                NativeMessage::VideoCodecConfig(cfg) => {
                    let _ = received_tx.send(format!("vcfg:{:?}", cfg.mode));
                }
                _ => {}
            }
        }
    });

    let observer = RecordingSessionObserver::new();
    let mut host = default_mobile_host(MobileProtocol::Native, port);
    host.pinned_cert_sha256 = Some(fp_hex);

    let session = MobileDesktopSession::connect(host, observer.clone()).expect("connect mobile");

    observer
        .wait_for(Duration::from_secs(5), |st| {
            st.ready.is_some()
                && !st.video_frames.is_empty()
                && !st.tile_overlays.is_empty()
                && !st.audio_packets.is_empty()
                && !st.cursors.is_empty()
                && st
                    .gamepad_statuses
                    .iter()
                    .any(|g| g.kind == MobileGamepadStatusKind::SlotState)
                && st
                    .gamepad_statuses
                    .iter()
                    .any(|g| g.kind == MobileGamepadStatusKind::Rumble)
                && !st.codec_statuses.is_empty()
        })
        .await;

    // Brief yield to catch any spurious duplicate SlotState delivery if both arms forwarded it.
    tokio::time::sleep(Duration::from_millis(50)).await;

    {
        let st = observer.state.lock().unwrap();
        let caps = st.ready.as_ref().unwrap();
        assert_eq!(caps.host_name, "MobileLab");
        assert_eq!(caps.active_transport, MobileActiveTransport::Tcp);
        assert!(caps.touch_input_supported);
        assert!(caps.gamepad_supported);
        assert!(caps.mobile_abr_supported);
        assert_eq!(st.video_frames[0].codec, MobileActiveVideoCodec::Hevc);
        assert_eq!(st.video_frames[0].annex_b, vec![0, 0, 0, 1, 0x40, 0x01, 0xAA, 0xBB]);
        assert_eq!(st.tile_overlays[0].tiles.len(), 1);
        assert_eq!(st.cursors[0].standard_kind, "pointing_hand");
        let slot_states: Vec<_> = st
            .gamepad_statuses
            .iter()
            .filter(|g| g.kind == MobileGamepadStatusKind::SlotState)
            .collect();
        let rumbles: Vec<_> = st
            .gamepad_statuses
            .iter()
            .filter(|g| g.kind == MobileGamepadStatusKind::Rumble)
            .collect();
        assert_eq!(
            slot_states.len(),
            1,
            "SlotState must be delivered exactly 1x, got {:?}",
            st.gamepad_statuses
        );
        assert_eq!(
            rumbles.len(),
            1,
            "Rumble must be delivered exactly 1x, got {:?}",
            st.gamepad_statuses
        );
        assert_eq!(rumbles[0].large_motor, 180);

        // Decode delivered Opus frame via MobileOpusDecoder
        let opus_dec = MobileOpusDecoder::new().unwrap();
        match &st.audio_packets[0] {
            MobileAudioPacket::Opus { seq, payload } => {
                assert_eq!(*seq, 7);
                let pcm = opus_dec.decode_frame(payload.clone()).unwrap();
                assert_eq!(pcm.len(), AUDIO_FRAME_INTERLEAVED_SAMPLES);
            }
            other => panic!("expected Opus packet, got {other:?}"),
        }
    }

    // Exercise mobile inputs
    assert!(session.send_relative_mouse(12, -8, 0, 0, 0));
    session
        .send_touch_event(
            0,
            vec![MobileTouchContact {
                contact_id: 1,
                phase: MobileTouchPhase::Down,
                flags: 0x03,
                x: 400,
                y: 300,
                contact_width: 10,
                contact_height: 10,
                pressure: 512,
            }],
        )
        .unwrap();
    session
        .send_gamepad_event(MobileGamepadReport {
            slot: 0,
            connected: true,
            buttons: 0x1000,
            left_trigger: 0,
            right_trigger: 128,
            thumb_lx: 0,
            thumb_ly: 0,
            thumb_rx: 0,
            thumb_ry: 0,
            seq: 1,
        })
        .unwrap();

    // Exercise hardware decode error escalation: 4 IDR keyframe requests, then 5th steps HEVC -> H264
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

    let mut seen = Vec::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(4);
    while tokio::time::Instant::now() < deadline {
        if let Ok(Some(tag)) =
            tokio::time::timeout(Duration::from_millis(100), received_rx.recv()).await
        {
            seen.push(tag);
            if seen.iter().any(|s| s == "touch:1")
                && seen.iter().any(|s| s == "gamepad:0:4096")
                && seen.iter().any(|s| s == "relmouse:12,-8")
                && seen.iter().any(|s| s == "vcfg:H264")
            {
                break;
            }
        }
    }
    assert!(seen.iter().any(|s| s == "touch:1"), "seen={seen:?}");
    assert!(seen.iter().any(|s| s == "gamepad:0:4096"), "seen={seen:?}");
    assert!(seen.iter().any(|s| s == "relmouse:12,-8"), "seen={seen:?}");
    assert!(seen.iter().any(|s| s == "keyframe"), "seen={seen:?}");
    assert!(seen.iter().any(|s| s == "vcfg:H264"), "seen={seen:?}");

    session.disconnect();
    observer
        .wait_for(Duration::from_secs(3), |st| {
            st.states
                .iter()
                .any(|s| matches!(s, MobileSessionState::Disconnected { .. }))
        })
        .await;
    let _ = tokio::time::timeout(Duration::from_secs(2), server_task).await;
}

#[tokio::test]
async fn mobile_desktop_session_native_v2_quic_loopback() {
    init_mobile_core();
    let dir = unique_temp_dir("native-quic");
    let (cert_der, key_der, fp_hex) =
        load_or_generate_host_cert(&dir.0).expect("generate quic cert");
    let cert_sha = cert_sha256_bytes(&cert_der);
    let server_cfg = build_quic_server_config(cert_der, key_der).expect("quic server cfg");
    let bind_addr: SocketAddr = "127.0.0.1:0".parse().unwrap();
    let endpoint = quinn::Endpoint::server(server_cfg, bind_addr).expect("quic server endpoint");
    let port = endpoint.local_addr().unwrap().port();
    let secret = "VXD-DEMO-MOBILE-TOKEN";

    let server_task = tokio::spawn(async move {
        let incoming = endpoint.accept().await.expect("accept quic");
        let conn = incoming.await.expect("quic handshake");
        let (mut ctrl_send, mut ctrl_recv) = conn.accept_bi().await.expect("accept control bi");
        assert_eq!(
            read_lane_header(&mut ctrl_recv).await.unwrap(),
            QuicLaneId::Control
        );

        let server_nonce = [0x33u8; 32];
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
            secret,
            &cert_sha,
            &server_nonce,
            &auth.client_nonce,
            &auth.hmac_sha256,
        ));
        let server_hmac =
            compute_server_auth_hmac(secret, &cert_sha, &server_nonce, &auth.client_nonce);
        write_native_message(
            &mut ctrl_send,
            &NativeMessage::AuthResult(AuthResultPayload {
                ok: true,
                message: "ok".into(),
                server_hmac,
                host_name: "QuicLab".into(),
                width: 1280,
                height: 720,
                audio_supported: true,
                audio_allowed: true,
                video_h264_supported: true,
                mobile_abr_supported: true,
                ..Default::default()
            }),
        )
        .await
        .unwrap();

        // Open host->client Media unidirectional lane and deliver raw H.264 Annex-B frame
        let mut vid_send = conn.open_uni().await.expect("open media uni");
        write_lane_header(&mut vid_send, QuicLaneId::Media)
            .await
            .unwrap();
        write_native_message(
            &mut vid_send,
            &NativeMessage::VideoFrame(NativeVideoFrame {
                monitor_index: 0,
                codec: ActiveVideoCodec::H264,
                width: 1280,
                height: 720,
                seq: 1,
                is_keyframe: true,
                bitrate_kbps: 2000,
                data: vec![0, 0, 0, 1, 0x67, 0x42, 0xE0, 0x1F],
            }),
        )
        .await
        .unwrap();

        // Send Opus audio over QUIC unreliable datagram
        let mut opus_enc = NativeAudioEncoder::new().unwrap();
        let opus_bytes = opus_enc
            .encode_frame(&vec![0.02f32; AUDIO_FRAME_INTERLEAVED_SAMPLES])
            .unwrap();
        let dgram = encode_audio_datagram(&NativeAudioFrame {
            seq: 11,
            timestamp_ms: 0,
            codec: AudioCodec::Opus,
            sample_rate: AUDIO_SAMPLE_RATE,
            channels: 2,
            payload: opus_bytes,
        })
        .unwrap();
        let _ = conn.send_datagram(dgram);

        // Keep connection alive briefly until client closes
        let _ = tokio::time::timeout(Duration::from_secs(3), conn.closed()).await;
    });

    let observer = RecordingSessionObserver::new();
    let mut host = default_mobile_host(MobileProtocol::Native, port);
    host.transport_mode = MobileTransportMode::Quic;
    host.pinned_cert_sha256 = Some(fp_hex);

    let session = MobileDesktopSession::connect(host, observer.clone()).expect("connect quic");
    observer
        .wait_for(Duration::from_secs(5), |st| {
            st.ready.is_some() && !st.video_frames.is_empty() && !st.audio_packets.is_empty()
        })
        .await;

    {
        let st = observer.state.lock().unwrap();
        let caps = st.ready.as_ref().unwrap();
        assert_eq!(caps.active_transport, MobileActiveTransport::Quic);
        assert_eq!(caps.host_name, "QuicLab");
        assert_eq!(st.video_frames[0].codec, MobileActiveVideoCodec::H264);
        assert!(matches!(
            st.audio_packets[0],
            MobileAudioPacket::Opus { seq: 11, .. }
        ));
    }

    session.disconnect();
    let _ = tokio::time::timeout(Duration::from_secs(2), server_task).await;
}

#[tokio::test]
async fn mobile_desktop_session_direct_vnc_loopback() {
    init_mobile_core();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let vnc_pass = "demo1234";

    let (got_input_tx, got_input_rx) = tokio::sync::oneshot::channel::<bool>();

    let server_task = tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.unwrap();
        // 1. RFB 3.8 version handshake
        sock.write_all(b"RFB 003.008\n").await.unwrap();
        let mut client_ver = [0u8; 12];
        sock.read_exact(&mut client_ver).await.unwrap();
        assert_eq!(&client_ver, b"RFB 003.008\n");

        // 2. Security type 2 (VNCAuth)
        sock.write_all(&[1u8, 2u8]).await.unwrap();
        let mut chosen = [0u8; 1];
        sock.read_exact(&mut chosen).await.unwrap();
        assert_eq!(chosen[0], 2);

        let challenge = [0x12u8; 16];
        sock.write_all(&challenge).await.unwrap();
        let mut response = [0u8; 16];
        sock.read_exact(&mut response).await.unwrap();
        assert_eq!(response, vnc_auth_encrypt_challenge(vnc_pass, &challenge));
        sock.write_all(&0u32.to_be_bytes()).await.unwrap(); // SecurityResult OK

        // 3. ClientInit
        let mut shared = [0u8; 1];
        sock.read_exact(&mut shared).await.unwrap();

        // 4. ServerInit: 64x48 BGRA32 LE, name "VncLab"
        let mut init = Vec::new();
        init.extend_from_slice(&64u16.to_be_bytes());
        init.extend_from_slice(&48u16.to_be_bytes());
        // PixelFormat (16 bytes): bpp=32, depth=24, big_endian=0, true_color=1, max RGB=255, shifts R=16 G=8 B=0
        init.extend_from_slice(&[
            32, 24, 0, 1, 0, 255, 0, 255, 0, 255, 16, 8, 0, 0, 0, 0,
        ]);
        init.extend_from_slice(&6u32.to_be_bytes());
        init.extend_from_slice(b"VncLab");
        sock.write_all(&init).await.unwrap();

        let mut sent_frame = false;
        let mut msg_type = [0u8; 1];
        while sock.read_exact(&mut msg_type).await.is_ok() {
            match msg_type[0] {
                0 => {
                    // SetPixelFormat (19 bytes)
                    let mut buf = [0u8; 19];
                    sock.read_exact(&mut buf).await.unwrap();
                }
                2 => {
                    // SetEncodings
                    let mut hdr = [0u8; 3];
                    sock.read_exact(&mut hdr).await.unwrap();
                    let count = u16::from_be_bytes([hdr[1], hdr[2]]) as usize;
                    let mut encs = vec![0u8; count * 4];
                    sock.read_exact(&mut encs).await.unwrap();
                }
                3 => {
                    // FramebufferUpdateRequest (9 bytes)
                    let mut req = [0u8; 9];
                    sock.read_exact(&mut req).await.unwrap();
                    if !sent_frame {
                        sent_frame = true;
                        let mut fbu = Vec::new();
                        fbu.push(0); // FramebufferUpdate
                        fbu.push(0); // padding
                        fbu.extend_from_slice(&1u16.to_be_bytes()); // 1 rect
                        fbu.extend_from_slice(&0u16.to_be_bytes()); // x
                        fbu.extend_from_slice(&0u16.to_be_bytes()); // y
                        fbu.extend_from_slice(&64u16.to_be_bytes()); // w
                        fbu.extend_from_slice(&48u16.to_be_bytes()); // h
                        fbu.extend_from_slice(&0i32.to_be_bytes()); // Raw encoding
                        // Client sets RGBX (R shift 0, G shift 8, B shift 16)
                        for _ in 0..(64 * 48) {
                            fbu.extend_from_slice(&[0x11, 0x22, 0xFF, 0xFF]);
                        }
                        sock.write_all(&fbu).await.unwrap();
                    }
                }
                4 => {
                    // KeyEvent (7 bytes)
                    let mut buf = [0u8; 7];
                    sock.read_exact(&mut buf).await.unwrap();
                }
                5 => {
                    // PointerEvent (5 bytes)
                    let mut buf = [0u8; 5];
                    sock.read_exact(&mut buf).await.unwrap();
                    let _ = got_input_tx.send(true);
                    break;
                }
                _ => break,
            }
        }
    });

    let observer = RecordingSessionObserver::new();
    let mut host = default_mobile_host(MobileProtocol::Vnc, port);
    host.password = Some(vnc_pass.into());
    host.enable_audio = false;

    let session = MobileDesktopSession::connect(host, observer.clone()).expect("connect vnc");
    observer
        .wait_for(Duration::from_secs(5), |st| {
            st.ready.is_some() && !st.rgba_frames.is_empty()
        })
        .await;

    {
        let st = observer.state.lock().unwrap();
        let caps = st.ready.as_ref().unwrap();
        assert_eq!(caps.protocol, MobileProtocol::Vnc);
        assert_eq!(caps.host_name, "VncLab");
        assert_eq!(caps.width, 64);
        assert_eq!(caps.height, 48);
        assert_eq!(st.rgba_frames[0].rgba.len(), 64 * 48 * 4);
    }

    session.send_mouse(10, 12, 1);
    assert!(tokio::time::timeout(Duration::from_secs(3), got_input_rx)
        .await
        .unwrap()
        .unwrap());
    session.disconnect();
    let _ = tokio::time::timeout(Duration::from_secs(2), server_task).await;
}

struct RecordingCompanionObserver {
    events: Mutex<Vec<String>>,
    vault_locked: Mutex<Option<String>>,
    notify: Notify,
}

impl RecordingCompanionObserver {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            events: Mutex::new(Vec::new()),
            vault_locked: Mutex::new(None),
            notify: Notify::new(),
        })
    }

    async fn wait_for_event(&self, wanted: &str, timeout: Duration) {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            if self.events.lock().unwrap().iter().any(|e| e == wanted) {
                return;
            }
            let now = tokio::time::Instant::now();
            assert!(now < deadline, "timed out waiting for companion event {wanted}");
            let _ = tokio::time::timeout(deadline - now, self.notify.notified()).await;
        }
    }

    async fn wait_for_vault_lock(&self, timeout: Duration) -> String {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            if let Some(reason) = self.vault_locked.lock().unwrap().clone() {
                return reason;
            }
            let now = tokio::time::Instant::now();
            assert!(now < deadline, "timed out waiting for companion vault lock callback");
            let _ = tokio::time::timeout(deadline - now, self.notify.notified()).await;
        }
    }
}

impl MobileCompanionObserver for RecordingCompanionObserver {
    fn on_event_json(&self, event_type: String, _payload_json: String) {
        self.events.lock().unwrap().push(event_type);
        self.notify.notify_waiters();
    }
    fn on_vault_locked(&self, reason: String) {
        *self.vault_locked.lock().unwrap() = Some(reason);
        self.notify.notify_waiters();
    }
    fn on_disconnected(&self, _close_code: Option<u16>, _reason: String) {
        self.notify.notify_waiters();
    }
}

#[tokio::test]
async fn mobile_companion_client_e2e_and_vault_lock_423() {
    init_mobile_core();
    let dir = unique_temp_dir("companion-e2e");
    let store = Arc::new(ConfigStore::new_at(dir.0.clone()));
    store
        .configure_vault_passphrase("MobileVaultPass!2026", false, Some(30), false)
        .expect("configure passphrase vault");
    let (_dev, dev_token) = store.add_companion_device("iPhone 16 Pro").unwrap();

    let mut server = start_companion_bridge_server(
        CompanionConfigHandle::Custom(store.clone()),
        "127.0.0.1",
        0,
        None,
    )
    .await
    .expect("start companion bridge");
    let port = server.local_addr.port();
    let fp = server.cert.sha256_hex.clone();

    // 1. Bad TLS pin fails pre-auth with TlsCertPinMismatch
    let bad_err = MobileCompanionClient::connect(MobileCompanionConfig {
        host: "127.0.0.1".into(),
        port,
        pinned_cert_sha256: "bb".repeat(32),
        device_token: dev_token.as_str().to_string(),
        device_name: Some("iPhone 16 Pro".into()),
        ssh_tunnel: None,
    })
    .await
    .err()
    .expect("bad pin must fail");
    assert!(matches!(bad_err, MobileError::TlsCertPinMismatch { .. }));

    // 2. Valid pin connects, verifies mutual HMAC, opens WS, runs REST CRUD
    let client = MobileCompanionClient::connect(MobileCompanionConfig {
        host: "127.0.0.1".into(),
        port,
        pinned_cert_sha256: fp.clone(),
        device_token: dev_token.as_str().to_string(),
        device_name: Some("iPhone 16 Pro".into()),
        ssh_tunnel: None,
    })
    .await
    .expect("connect companion client");
    assert_eq!(client.meta().cert_sha256_hex, fp);
    assert_eq!(client.meta().device_label, "iPhone 16 Pro");

    let obs = RecordingCompanionObserver::new();
    client
        .start_events_stream(obs.clone())
        .await
        .expect("start ws stream");
    obs.wait_for_event("companion_hello", Duration::from_secs(4))
        .await;

    let summary = client.summary_json().await.expect("summary");
    assert!(summary.contains("desktopVersion"));

    let created = client
        .create_thread_json("sandbox-win11".into(), Some("Mobile QA Thread".into()))
        .await
        .expect("create thread");
    let created_val: serde_json::Value = serde_json::from_str(&created).unwrap();
    let tid = created_val["id"].as_str().unwrap().to_string();

    let fetched = client.get_thread_json(tid.clone()).await.expect("get thread");
    assert!(fetched.contains("Mobile QA Thread"));
    let _ = client
        .patch_thread_json(tid.clone(), Some("Renamed Mobile Thread".into()), None)
        .await
        .expect("patch thread");
    let playbooks = client.list_playbooks_json(None).await.expect("playbooks");
    assert!(playbooks.starts_with('['));
    let approvals = client.list_approvals_json().await.expect("approvals");
    assert!(approvals.starts_with('['));
    client.delete_thread(tid).await.expect("delete thread");

    // 3. Locking desktop Security Vault fires on_vault_locked immediately AND returns VaultLocked (423)
    store.lock_vault().expect("lock vault");
    let lock_reason = obs.wait_for_vault_lock(Duration::from_secs(4)).await;
    assert!(!lock_reason.is_empty());

    let locked_err = client.summary_json().await.unwrap_err();
    assert!(
        matches!(locked_err, MobileError::VaultLocked { .. }),
        "expected VaultLocked, got {locked_err:?}"
    );

    client.stop_events_stream();
    server.shutdown(CompanionDisconnectReason::BridgeDisabled);
}
