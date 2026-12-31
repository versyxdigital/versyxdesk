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
use versyxdesk_core::desktop::clipboard_image::encode_rgba_to_clipboard_png;
use versyxdesk_core::desktop::keysyms::{resolve_keysym, text_to_key_events};
use versyxdesk_core::desktop::native_proto::{
    ActiveVideoCodec, AnnotationEventPayload, AudioCodec, AuthResultPayload, CursorBitmapEncoding,
    FILE_CHUNK_SIZE, FileBrowserOp, FileBrowserResponsePayload, FileChunkPayload,
    FileTransferDirection, FileTransferEventPayload, FileTransferPhase, GamepadDriverState,
    GamepadStatusKind, GamepadStatusPayload, IncrementalSha256, MAX_CHUNKED_FILE_BYTES,
    NativeAudioFrame, NativeCursorShapeUpdate, NativeFrameUpdate, NativeMessage, NativeVideoFrame,
    RemoteWalkFileEntry, ServerHelloPayload, StandardCursorKind, VideoCodecStatusPayload,
    build_server_tls_config, cert_sha256_bytes, compute_server_auth_hmac,
    encode_dirty_tile_from_rgba, load_or_generate_host_cert, read_native_message,
    read_native_message_with_limit, verify_client_auth_hmac, write_native_message,
};
use versyxdesk_core::desktop::quic_transport::{
    QuicLaneId, build_quic_server_config, encode_audio_datagram, read_lane_header,
    write_lane_header,
};
use versyxdesk_core::server::companion::{CompanionConfigHandle, start_companion_bridge_server};
use versyxdesk_core::store::backup::{
    BackupExportOptions, BackupImportMode, decrypt_and_preview_backup, export_backup_bytes,
};
use versyxdesk_core::store::config::{ConfigStore, UpsertHostInput};
use versyxdesk_core::types::{HostProtocol, KeyDeckEntry, NewlineMode, SshAuthMethod, SshTunnelConfig};
use versyxdesk_mobile_core::{
    KEYMAP_SCHEMA_VERSION, MAX_KEYMAP_CONTROLS, MAX_KEYMAP_JSON_BYTES, MobileActiveTransport,
    MobileActiveVideoCodec, MobileAnnotationPoint, MobileAnnotationStatus, MobileAudioPacket,
    MobileAudioStatus, MobileBackupExportRequest, MobileBackupPreview, MobileCompanionClient,
    MobileCompanionConfig, MobileCompanionObserver, MobileCompanionPairingUri, MobileCursorShape,
    MobileDesktopSession, MobileDisplayModeResponse, MobileError, MobileFileTransferAck,
    MobileFileTransferObserver, MobileGamepadReport, MobileGamepadStatus, MobileGamepadStatusKind,
    MobileHdrToneMap, MobileHostConfig, MobileHostReachabilityState, MobileKeyValueArg,
    MobileKeymapAction, MobileKeymapButtonShape, MobileKeymapControl, MobileKeymapControlKind,
    MobileKeymapProfile, MobileKeymapRadialSlice, MobileMonitorInfo, MobileOpusDecoder,
    MobilePairingUri, MobilePrivacyCurtainStatus, MobileProtocol, MobileRdpSecurity,
    MobileReachabilityTarget, MobileRgbaFrame, MobileSessionCapabilities, MobileSessionObserver,
    MobileSessionState, MobileShellEvent, MobileShortcutButton, MobileSshAuthMethod,
    MobileSshTunnelConfig, MobileSupportChatMessage, MobileTelemetry, MobileTerminalEmulator,
    MobileTileOverlay, MobileTokenRole, MobileTouchContact, MobileTouchPhase, MobileTransportMode,
    MobileVersyxUri, MobileVideoCodecConfig, MobileVideoCodecMode, MobileVideoCodecStatus,
    MobileVideoFrame, MobileViewportScaleMode, apply_pinch_zoom, compute_keyboard_safe_pan,
    compute_pinch_zoom_pan, compute_viewport_layout, create_encrypted_backup_archive,
    decrypt_backup_archive, decrypt_backup_preview, default_keymap_presets,
    default_mobile_key_deck, encode_terminal_keystroke, export_keymap_profile_json,
    hash_clipboard_image_rgba_sha256, i18n_resolve_os_locale, i18n_supported_locales,
    i18n_system_default_label, i18n_t, i18n_t_fmt, i18n_t_plural, import_keymap_profile_json,
    init_mobile_core, mobile_core_version, normalize_cert_fingerprint, parse_annex_b_access_unit,
    parse_companion_pairing_uri, parse_host_pairing_uri, parse_versyx_uri,
    probe_hosts_reachability, send_wake_on_lan, validate_key_deck_entry, validate_keymap_profile,
    viewport_point_to_desktop,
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
        MobileVersyxUri::CompanionBridge { uri } => {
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

// ============================================================================
// Milestone 26 Phase 1 Foundation Tests (.vxdbackup, Annex-B, Viewport,
// Key Deck, Unicode Input & Bounded Reachability Probing)
// ============================================================================

#[test]
fn mobile_backup_archive_desktop_mobile_roundtrip_and_redaction() {
    let dir = unique_temp_dir("m26-backup-roundtrip");
    let src_store = ConfigStore::new_at(dir.0.join("src"));
    let dst_store = ConfigStore::new_at(dir.0.join("dst"));

    let demo_token = "VXD-DEMO-SECRET-9999";
    let demo_pem = "-----BEGIN OPENSSH PRIVATE KEY-----\nDEMO-MOBILE-KEY-PAYLOAD\n-----END OPENSSH PRIVATE KEY-----";
    let demo_key_pass = "ssh-key-passphrase-demo";

    src_store.upsert_host(UpsertHostInput {
        id: Some("studio-pc".into()),
        name: "Studio PC".into(),
        description: Some("Primary Windows host".into()),
        protocol: Some(HostProtocol::Native),
        hostname: "198.51.100.42".into(),
        port: Some(4685),
        password: Some(demo_token.into()),
        pinned_cert_sha256: Some("cd".repeat(32)),
        mac_address: Some("AA:BB:CC:DD:EE:01".into()),
        tags: Some(vec!["studio".into(), "gpu".into()]),
        ssh_tunnel: Some(SshTunnelConfig {
            enabled: true,
            jump_host: "203.0.113.10".into(),
            jump_port: 2222,
            username: "bastion-user".into(),
            auth_method: SshAuthMethod::PrivateKey,
            private_key_path: None,
            private_key_pem: Some(demo_pem.into()),
            key_passphrase: Some(demo_key_pass.into()),
            password: None,
            pinned_host_key_sha256: Some("SHA256:DemoBastionFingerprint".into()),
            use_known_hosts: false,
        }),
        ..Default::default()
    });
    src_store
        .set_global_key_deck(vec![KeyDeckEntry {
            id: "studio-term".into(),
            label: "Terminal".into(),
            keys: vec!["Win".into(), "x".into()],
            description: Some("Quick Power User menu".into()),
        }])
        .expect("set global key deck");
    src_store.set_language(versyxdesk_core::i18n::LanguagePreference::Locale(
        versyxdesk_core::i18n::Locale::Ja,
    ));

    // 1. Desktop -> Mobile full import
    let passphrase = "MobileDesktopSync!2026";
    let desktop_bytes = export_backup_bytes(
        &src_store,
        &BackupExportOptions {
            include_host_secrets: true,
            include_ai_providers: false,
            include_playbooks: true,
            include_preferences: true,
        },
        passphrase,
    )
    .expect("desktop export");

    let imported = decrypt_backup_archive(desktop_bytes.clone(), passphrase.into())
        .expect("mobile decrypt_backup_archive");
    assert!(imported.hosts_count >= 1);
    assert_eq!(imported.hosts_with_secrets, 1);
    assert!(imported.includes_host_secrets);
    assert_eq!(imported.skipped_sandbox_hosts, 0);
    assert_eq!(imported.ui_language.as_deref(), Some("ja"));
    assert_eq!(imported.key_deck.len(), 1);
    assert_eq!(imported.key_deck[0].id, "studio-term");

    let studio = imported
        .hosts
        .iter()
        .find(|h| h.id == "studio-pc")
        .expect("studio-pc present in desktop backup");
    assert_eq!(studio.password.as_deref(), Some(demo_token));
    let ssh = studio.ssh_tunnel.as_ref().expect("ssh tunnel imported");
    assert_eq!(ssh.private_key_pem.as_deref(), Some(demo_pem));
    assert_eq!(ssh.key_passphrase.as_deref(), Some(demo_key_pass));
    assert_eq!(studio.tags, vec!["studio", "gpu"]);

    // Verify redacted Debug across MobileBackupImport, MobileBackupHostEntry & MobileBackupExportRequest
    let debug_import = format!("{imported:?}");
    let debug_host = format!("{studio:?}");
    for secret in [demo_token, demo_pem, demo_key_pass] {
        assert!(!debug_import.contains(secret), "MobileBackupImport Debug leaked secret!");
        assert!(!debug_host.contains(secret), "MobileBackupHostEntry Debug leaked secret!");
    }

    // Wrong passphrase & tampered AAD envelope both fail cleanly
    let bad_pass = decrypt_backup_archive(desktop_bytes.clone(), "WrongPassphrase!2026".into())
        .unwrap_err();
    assert!(matches!(bad_pass, MobileError::Backup { .. }));

    let mut tampered_env: serde_json::Value = serde_json::from_slice(&desktop_bytes).unwrap();
    tampered_env["appVersion"] = serde_json::Value::String("9.9.9".into());
    let tampered_err = decrypt_backup_archive(
        serde_json::to_vec(&tampered_env).unwrap(),
        passphrase.into(),
    )
    .unwrap_err();
    assert!(matches!(tampered_err, MobileError::Backup { .. }));

    // 2. Mobile -> Desktop roundtrip (both with secrets and sanitized template without secrets)
    let export_req = MobileBackupExportRequest {
        include_host_secrets: true,
        hosts: vec![studio.clone()],
        key_deck: imported.key_deck.clone(),
        ui_language: Some("de".into()),
    };
    let debug_req = format!("{export_req:?}");
    for secret in [demo_token, demo_pem, demo_key_pass] {
        assert!(
            !debug_req.contains(secret),
            "MobileBackupExportRequest Debug leaked secret!"
        );
    }

    let mobile_bytes = create_encrypted_backup_archive(export_req, passphrase.into())
        .expect("mobile export with secrets");
    let desktop_dec = decrypt_and_preview_backup(&dst_store, &mobile_bytes, passphrase)
        .expect("desktop decrypts mobile archive");
    assert_eq!(desktop_dec.summary.hosts_count, 1);
    assert_eq!(desktop_dec.summary.hosts_with_secrets, 1);
    assert_eq!(
        desktop_dec.payload.hosts[0].password.as_deref(),
        Some(demo_token)
    );
    assert_eq!(
        desktop_dec
            .payload
            .hosts[0]
            .ssh_tunnel
            .as_ref()
            .unwrap()
            .private_key_pem
            .as_deref(),
        Some(demo_pem)
    );
    assert_eq!(
        desktop_dec.payload.ui.as_ref().unwrap().language,
        versyxdesk_core::i18n::LanguagePreference::Locale(versyxdesk_core::i18n::Locale::De)
    );
    let applied = dst_store
        .apply_backup(desktop_dec.payload, BackupImportMode::Merge)
        .expect("desktop apply mobile backup");
    assert_eq!(applied.hosts_imported, 1);

    // Sanitized mobile export (include_host_secrets = false) strips all credentials
    let tpl_bytes = create_encrypted_backup_archive(
        MobileBackupExportRequest {
            include_host_secrets: false,
            hosts: vec![studio.clone()],
            key_deck: vec![],
            ui_language: None,
        },
        passphrase.into(),
    )
    .expect("mobile sanitized export");
    let tpl_dec = decrypt_backup_archive(tpl_bytes, passphrase.into()).expect("decrypt template");
    assert_eq!(tpl_dec.hosts_with_secrets, 0);
    assert!(tpl_dec.hosts[0].password.is_none());
    let tpl_ssh = tpl_dec.hosts[0].ssh_tunnel.as_ref().unwrap();
    assert!(tpl_ssh.private_key_pem.is_none());
    assert!(tpl_ssh.key_passphrase.is_none());
    assert!(tpl_ssh.password.is_none());

    // 3. Oversized SSH PEM (> 1 MiB) rejected upfront with InvalidArgument
    let mut bad_host = studio.clone();
    bad_host.ssh_tunnel.as_mut().unwrap().private_key_pem =
        Some("A".repeat(versyxdesk_core::desktop::ssh_tunnel::MAX_SSH_PRIVATE_KEY_BYTES as usize + 1));
    let oversized_err = create_encrypted_backup_archive(
        MobileBackupExportRequest {
            include_host_secrets: true,
            hosts: vec![bad_host],
            key_deck: vec![],
            ui_language: None,
        },
        passphrase.into(),
    )
    .unwrap_err();
    assert!(matches!(oversized_err, MobileError::InvalidArgument { .. }));

    // 4. Reserved `sandbox-win11` host ID is rejected cleanly during mobile export
    let mut reserved_host = studio.clone();
    reserved_host.id = "sandbox-win11".into();
    let reserved_err = create_encrypted_backup_archive(
        MobileBackupExportRequest {
            include_host_secrets: false,
            hosts: vec![reserved_host],
            key_deck: vec![],
            ui_language: None,
        },
        passphrase.into(),
    )
    .unwrap_err();
    assert!(matches!(reserved_err, MobileError::InvalidArgument { .. }));
}

#[test]
fn annex_b_parser_h264_and_hevc_avcc_csd_and_malformed_safety() {
    // 1. H.264 IDR with mixed 4-byte & 3-byte start codes, AUD, SPS, PPS, SEI, extra 0x00 stuffing
    let mut h264_idr = Vec::new();
    h264_idr.extend_from_slice(&[0x00, 0x00, 0x00, 0x01, 0x09, 0x10]); // AUD (type 9)
    h264_idr.extend_from_slice(&[0x00, 0x00, 0x00, 0x01, 0x67, 0x64, 0x00, 0x28]); // SPS (type 7)
    h264_idr.extend_from_slice(&[0x00, 0x00, 0x01, 0x68, 0xEE, 0x3C, 0x80]); // PPS (type 8, 3-byte SC)
    h264_idr.extend_from_slice(&[0x00, 0x00, 0x00, 0x00, 0x01, 0x06, 0x05, 0x01]); // Extra 0x00 + SEI (type 6)
    h264_idr.extend_from_slice(&[0x00, 0x00, 0x00, 0x01, 0x65, 0x88, 0x84, 0x21]); // IDR (type 5)

    let parsed = parse_annex_b_access_unit(MobileActiveVideoCodec::H264, h264_idr)
        .expect("parse H.264 IDR");
    assert_eq!(parsed.codec, MobileActiveVideoCodec::H264);
    assert!(parsed.vps.is_empty());
    assert_eq!(parsed.sps, vec![vec![0x67, 0x64, 0x00, 0x28]]);
    assert_eq!(parsed.pps, vec![vec![0x68, 0xEE, 0x3C, 0x80]]);
    assert_eq!(
        parsed.csd0,
        vec![0x00, 0x00, 0x00, 0x01, 0x67, 0x64, 0x00, 0x28]
    );
    assert_eq!(
        parsed.csd1,
        vec![0x00, 0x00, 0x00, 0x01, 0x68, 0xEE, 0x3C, 0x80]
    );
    assert!(parsed.is_idr);
    assert!(parsed.has_parameter_sets);
    assert_eq!(parsed.vcl_nal_count, 1);
    assert_eq!(parsed.total_nal_count, 5);
    // AVCC sample data must contain 4-byte BE length-prefixed SEI + IDR (no AUD/SPS/PPS)
    assert_eq!(
        parsed.avcc_sample_data,
        vec![
            0x00, 0x00, 0x00, 0x03, 0x06, 0x05, 0x01, // SEI (3 bytes)
            0x00, 0x00, 0x00, 0x04, 0x65, 0x88, 0x84, 0x21, // IDR (4 bytes)
        ]
    );

    // 2. H.264 non-IDR P-frame
    let h264_p = vec![0x00, 0x00, 0x01, 0x41, 0x9A, 0x22, 0x00];
    let p_parsed =
        parse_annex_b_access_unit(MobileActiveVideoCodec::H264, h264_p).expect("parse H.264 P");
    assert!(!p_parsed.is_idr);
    assert!(!p_parsed.has_parameter_sets);
    assert!(p_parsed.csd0.is_empty());
    assert!(p_parsed.csd1.is_empty());
    assert_eq!(p_parsed.vcl_nal_count, 1);
    // Trailing single 0x00 byte at EOF preserved!
    assert_eq!(
        p_parsed.avcc_sample_data,
        vec![0x00, 0x00, 0x00, 0x04, 0x41, 0x9A, 0x22, 0x00]
    );

    // 3. HEVC IDR with VPS (32), SPS (33), PPS (34), AUD (35), IDR_W_RADL (19)
    let mut hevc_idr = Vec::new();
    hevc_idr.extend_from_slice(&[0x00, 0x00, 0x00, 0x01, 0x46, 0x01, 0x10]); // AUD (35 << 1 = 0x46)
    hevc_idr.extend_from_slice(&[0x00, 0x00, 0x00, 0x01, 0x40, 0x01, 0x0C, 0x01]); // VPS (32 << 1 = 0x40)
    hevc_idr.extend_from_slice(&[0x00, 0x00, 0x01, 0x42, 0x01, 0x01, 0x60]); // SPS (33 << 1 = 0x42)
    hevc_idr.extend_from_slice(&[0x00, 0x00, 0x00, 0x01, 0x44, 0x01, 0xC1, 0x73]); // PPS (34 << 1 = 0x44)
    hevc_idr.extend_from_slice(&[0x00, 0x00, 0x00, 0x01, 0x26, 0x01, 0xAF, 0x99]); // IDR_W_RADL (19 << 1 = 0x26)
    hevc_idr.extend_from_slice(&[0x00, 0x00, 0x00]); // EOF zero-byte stuffing (>= 3 zeros trimmed)

    let hevc = parse_annex_b_access_unit(MobileActiveVideoCodec::Hevc, hevc_idr)
        .expect("parse HEVC IDR");
    assert_eq!(hevc.vps, vec![vec![0x40, 0x01, 0x0C, 0x01]]);
    assert_eq!(hevc.sps, vec![vec![0x42, 0x01, 0x01, 0x60]]);
    assert_eq!(hevc.pps, vec![vec![0x44, 0x01, 0xC1, 0x73]]);
    assert!(hevc.has_parameter_sets);
    assert!(hevc.is_idr);
    assert!(hevc.csd1.is_empty());
    assert_eq!(
        hevc.csd0,
        vec![
            0x00, 0x00, 0x00, 0x01, 0x40, 0x01, 0x0C, 0x01,
            0x00, 0x00, 0x00, 0x01, 0x42, 0x01, 0x01, 0x60,
            0x00, 0x00, 0x00, 0x01, 0x44, 0x01, 0xC1, 0x73,
        ]
    );
    assert_eq!(
        hevc.avcc_sample_data,
        vec![0x00, 0x00, 0x00, 0x04, 0x26, 0x01, 0xAF, 0x99]
    );

    // 4. Edge & malformed inputs: Tiles rejected, truncated 1-byte HEVC & forbidden_zero_bit skipped
    assert!(matches!(
        parse_annex_b_access_unit(MobileActiveVideoCodec::Tiles, vec![0, 0, 1, 0x65]),
        Err(MobileError::InvalidArgument { .. })
    ));
    let empty = parse_annex_b_access_unit(MobileActiveVideoCodec::H264, vec![]).unwrap();
    assert_eq!(empty.total_nal_count, 0);
    assert!(!empty.is_idr);

    let malformed_hevc = vec![
        0x00, 0x00, 0x01, 0x26, // truncated 1-byte HEVC NAL (must not panic)
        0x00, 0x00, 0x01, 0xA6, 0x01, 0xFF, // forbidden_zero_bit = 1 (must be skipped)
    ];
    let safe = parse_annex_b_access_unit(MobileActiveVideoCodec::Hevc, malformed_hevc).unwrap();
    assert_eq!(safe.vcl_nal_count, 0);
    assert!(safe.avcc_sample_data.is_empty());

    // Oversized frame (> 16 MiB) and > 4096 NALs rejected
    let too_many_nals: Vec<u8> = std::iter::repeat_n([0x00u8, 0x00, 0x01, 0x41], 4097)
        .flatten()
        .collect();
    assert!(matches!(
        parse_annex_b_access_unit(MobileActiveVideoCodec::H264, too_many_nals),
        Err(MobileError::InvalidArgument { .. })
    ));
}

#[test]
fn viewport_layout_pinch_zoom_and_keyboard_safe_pan() {
    // 1. Fit mode on 800x400 landscape viewport for 1920x1080 desktop
    let fit = compute_viewport_layout(
        800.0,
        400.0,
        1920,
        1080,
        MobileViewportScaleMode::Fit,
        1.0,
        999.0,
        -999.0,
        0.0,
    );
    assert!((fit.base_scale - (400.0 / 1080.0)).abs() < 1e-4);
    assert!((fit.rendered_h - 400.0).abs() < 1e-3);
    assert!((fit.pan_x).abs() < 1e-4);
    assert!((fit.pan_y).abs() < 1e-4);

    // Coordinate projection: inside desktop bounds vs pillarbox outside bounds
    let center = viewport_point_to_desktop(400.0, 200.0, fit);
    assert!(center.in_bounds);
    assert!((center.x - 960).abs() <= 1);
    assert!((center.y - 540).abs() <= 1);
    let left_margin = viewport_point_to_desktop(5.0, 200.0, fit);
    assert!(!left_margin.in_bounds);
    assert_eq!(left_margin.x, 0);

    // 2. Fill and OneToOne modes + NaN/zero safety
    let fill = compute_viewport_layout(
        800.0,
        400.0,
        1920,
        1080,
        MobileViewportScaleMode::Fill,
        f32::NAN,
        0.0,
        0.0,
        0.0,
    );
    assert!((fill.base_scale - (800.0 / 1920.0)).abs() < 1e-4);
    assert_eq!(fill.zoom, 1.0);
    let one_to_one = compute_viewport_layout(
        800.0,
        400.0,
        1920,
        1080,
        MobileViewportScaleMode::OneToOne,
        0.5,
        0.0,
        0.0,
        0.0,
    );
    assert_eq!(one_to_one.base_scale, 1.0);
    assert_eq!(one_to_one.zoom, 0.5);

    // 3. Pinch-zoom focal anchor preservation (zooming 1.0 -> 2.5 at off-center point)
    let focus_x = 520.0;
    let focus_y = 260.0;
    let before = viewport_point_to_desktop(focus_x, focus_y, fit);
    let zoomed = apply_pinch_zoom(fit, 2.5, focus_x, focus_y);
    let zoomed_via_wrapper = compute_pinch_zoom_pan(
        800.0,
        400.0,
        1920,
        1080,
        MobileViewportScaleMode::Fit,
        1.0,
        0.0,
        0.0,
        2.5,
        focus_x,
        focus_y,
        0.0,
    );
    assert_eq!(zoomed, zoomed_via_wrapper);
    assert_eq!(zoomed.zoom, 2.5);
    let after_layout = compute_viewport_layout(
        800.0,
        400.0,
        1920,
        1080,
        MobileViewportScaleMode::Fit,
        zoomed.zoom,
        zoomed.pan_x,
        zoomed.pan_y,
        0.0,
    );
    let after = viewport_point_to_desktop(focus_x, focus_y, after_layout);
    assert!((before.x - after.x).abs() <= 2);
    assert!((before.y - after.y).abs() <= 2);

    // 4. Keyboard-safe panning on portrait phone (400x800, 1920x1080 Fit, keyboard 320 + toolbar 48)
    let portrait = compute_viewport_layout(
        400.0,
        800.0,
        1920,
        1080,
        MobileViewportScaleMode::Fit,
        1.5,
        0.0,
        0.0,
        0.0,
    );
    let kb_h = 320.0;
    let bar_h = 48.0;
    let occlusion = kb_h + bar_h;
    // Cursor near bottom (y = 920) is occluded by soft keyboard -> must shift upward cleanly
    let safe_tf = compute_keyboard_safe_pan(400.0, 800.0, kb_h, bar_h, 960, 920, portrait);
    assert!(safe_tf.pan_y < portrait.pan_y);
    let panned_layout = compute_viewport_layout(
        400.0,
        800.0,
        1920,
        1080,
        MobileViewportScaleMode::Fit,
        safe_tf.zoom,
        safe_tf.pan_x,
        safe_tf.pan_y,
        occlusion,
    );
    // Fixed-point invariant: re-feeding into compute_viewport_layout with same occlusion keeps exact pan_y
    assert!((panned_layout.pan_y - safe_tf.pan_y).abs() < 1e-4);
    let cursor_view_y = panned_layout.offset_y + 920.0 * panned_layout.effective_scale;
    assert!(
        cursor_view_y <= (800.0 - occlusion - 24.0) + 0.5,
        "cursor_view_y={cursor_view_y} did not clear keyboard + 24pt margin"
    );

    // Cursor already near top of viewport (y = 50) must not unnecessarily pan upward
    let top_tf = compute_keyboard_safe_pan(400.0, 800.0, kb_h, bar_h, 960, 50, portrait);
    assert!((top_tf.pan_y - portrait.pan_y).abs() < 1e-4);
}

#[test]
fn mobile_key_deck_defaults_validation_and_unicode_keysyms() {
    let deck = default_mobile_key_deck();
    assert!(deck.len() >= 10 && deck.len() <= 32);
    assert!(deck.iter().any(|b| b.id == "mobile-copy" && b.keys == vec!["ctrl", "c"]));
    assert!(deck.iter().any(|b| b.id == "mobile-paste" && b.keys == vec!["ctrl", "v"]));
    assert!(
        deck.iter()
            .any(|b| b.keys.iter().any(|k| k.eq_ignore_ascii_case("delete")))
    );
    for btn in &deck {
        assert!(!btn.label.is_empty());
        assert!(!btn.keys.is_empty());
        for k in &btn.keys {
            assert!(resolve_keysym(k).is_some(), "unresolvable key token {k}");
        }
    }

    // Valid custom shortcut normalizes & generates slug ID when empty
    let ok = validate_key_deck_entry(MobileShortcutButton {
        id: "   ".into(),
        label: "  Task View  ".into(),
        keys: vec![" Win ".into(), "Tab".into()],
        description: Some(" Open Windows Task View ".into()),
    })
    .expect("valid shortcut");
    assert_eq!(ok.id, "custom-task-view");
    assert_eq!(ok.label, "Task View");
    assert_eq!(ok.keys, vec!["win", "tab"]);

    // Reject invalid label, unknown key token, or > 6 keys
    assert!(validate_key_deck_entry(MobileShortcutButton {
        id: "x".into(),
        label: "   ".into(),
        keys: vec!["Ctrl".into(), "c".into()],
        description: None,
    })
    .is_err());
    assert!(validate_key_deck_entry(MobileShortcutButton {
        id: "x".into(),
        label: "Bad".into(),
        keys: vec!["Ctrl".into(), "NonExistentKey99".into()],
        description: None,
    })
    .is_err());
    assert!(validate_key_deck_entry(MobileShortcutButton {
        id: "x".into(),
        label: "TooMany".into(),
        keys: vec!["Ctrl", "Alt", "Shift", "Win", "a", "b", "c"]
            .into_iter()
            .map(String::from)
            .collect(),
        description: None,
    })
    .is_err());

    // Unicode European, Cyrillic & CJK IME text conversion produces exact X11 keysyms
    let steps = text_to_key_events("éß€Ж日本語한", NewlineMode::Enter);
    let pressed: Vec<u32> = steps
        .iter()
        .filter(|s| s.pressed == 1)
        .map(|s| s.keysym)
        .collect();
    assert_eq!(
        pressed,
        vec![
            0x00E9,                  // é (Latin-1)
            0x00DF,                  // ß (Latin-1)
            0x0100_0000 | ('€' as u32),
            0x0100_0000 | ('Ж' as u32),
            0x0100_0000 | ('日' as u32),
            0x0100_0000 | ('本' as u32),
            0x0100_0000 | ('語' as u32),
            0x0100_0000 | ('한' as u32),
        ]
    );
}

#[tokio::test]
async fn mobile_probe_hosts_reachability_loopback() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let live_port = listener.local_addr().unwrap().port();
    let accept_task = tokio::spawn(async move {
        while let Ok((_sock, _)) = listener.accept().await {}
    });

    // Bind & immediately drop an ephemeral listener to obtain a closed loopback port
    let closed_port = {
        let tmp = TcpListener::bind("127.0.0.1:0").await.unwrap();
        tmp.local_addr().unwrap().port()
    };

    let results = probe_hosts_reachability(
        vec![
            MobileReachabilityTarget {
                host_id: "live-direct".into(),
                hostname: "127.0.0.1".into(),
                port: live_port,
                has_wol_mac: false,
                ssh_jump_host: None,
                ssh_jump_port: None,
            },
            MobileReachabilityTarget {
                host_id: "closed-direct".into(),
                hostname: "127.0.0.1".into(),
                port: closed_port,
                has_wol_mac: false,
                ssh_jump_host: None,
                ssh_jump_port: None,
            },
            MobileReachabilityTarget {
                host_id: "live-bastion".into(),
                hostname: "192.0.2.99".into(),
                port: 4685,
                has_wol_mac: false,
                ssh_jump_host: Some("127.0.0.1".into()),
                ssh_jump_port: Some(live_port),
            },
        ],
        Some(500),
    )
    .await;

    accept_task.abort();

    let live = results.iter().find(|r| r.host_id == "live-direct").unwrap();
    assert_eq!(live.state, MobileHostReachabilityState::Online);
    assert!(live.latency_ms.is_some());

    let closed = results.iter().find(|r| r.host_id == "closed-direct").unwrap();
    assert_eq!(closed.state, MobileHostReachabilityState::Offline);

    let bastion = results.iter().find(|r| r.host_id == "live-bastion").unwrap();
    assert_eq!(bastion.state, MobileHostReachabilityState::Online);
}

// ============================================================================
// Milestone 27 Phase 1 Tests (Keymap Profiles, Chunked Resumable Transfers,
// File Browser CRUD/WalkFolder, StrokeSegment Annotations, Clipboard RGBA
// Hash & 76 Mobile i18n Keys Across All 12 Locales)
// ============================================================================

#[test]
fn mobile_keymap_presets_validation_and_json_roundtrip() {
    let presets = default_keymap_presets();
    assert_eq!(presets.len(), 3);
    let ids: Vec<&str> = presets.iter().map(|p| p.id.as_str()).collect();
    assert!(ids.contains(&"preset-fps-shooter"));
    assert!(ids.contains(&"preset-action-rpg"));
    assert!(ids.contains(&"preset-3d-cad"));

    for preset in &presets {
        let validated = validate_keymap_profile(preset.clone()).expect("preset must validate");
        let exported =
            export_keymap_profile_json(validated.clone()).expect("preset export must succeed");
        let imported =
            import_keymap_profile_json(exported).expect("preset re-import must succeed");
        assert_eq!(imported, validated);
    }

    // Normalization: key canonicalization, geometry clamping, and 0xF7FF gamepad mask enforcement
    let custom = MobileKeymapProfile {
        schema_version: KEYMAP_SCHEMA_VERSION,
        id: "my-custom-game".into(),
        name: "  Custom Game  ".into(),
        description: None,
        host_id: Some("studio-pc".into()),
        controls: vec![
            MobileKeymapControl {
                id: "btn-chord".into(),
                x: 1.8,
                y: -0.2,
                size: 0.99,
                opacity: 0.01,
                kind: MobileKeymapControlKind::KeyButton {
                    label: "Undo".into(),
                    shape: MobileKeymapButtonShape::Pill,
                    action: MobileKeymapAction::KeyChord {
                        keys: vec!["Ctrl".into(), "ctrl".into(), "Z".into()],
                    },
                    toggle_hold: false,
                },
            },
            MobileKeymapControl {
                id: "btn-gp".into(),
                x: 0.5,
                y: 0.5,
                size: 0.1,
                opacity: 0.8,
                kind: MobileKeymapControlKind::KeyButton {
                    label: "A".into(),
                    shape: MobileKeymapButtonShape::Circle,
                    action: MobileKeymapAction::GamepadButton {
                        button_mask: 0x1800, // bit 0x0800 reserved must be masked out
                    },
                    toggle_hold: false,
                },
            },
        ],
        updated_at: "2026-12-30T00:00:00Z".into(),
    };
    let clean = validate_keymap_profile(custom).expect("custom profile normalizes");
    assert_eq!(clean.name, "Custom Game");
    assert_eq!(clean.controls[0].x, 1.0);
    assert_eq!(clean.controls[0].y, 0.0);
    assert_eq!(clean.controls[0].size, 0.50);
    assert_eq!(clean.controls[0].opacity, 0.15);
    assert_eq!(
        clean.controls[0].kind,
        MobileKeymapControlKind::KeyButton {
            label: "Undo".into(),
            shape: MobileKeymapButtonShape::Pill,
            action: MobileKeymapAction::KeyChord {
                keys: vec!["ctrl".into(), "z".into()],
            },
            toggle_hold: false,
        }
    );
    assert_eq!(
        clean.controls[1].kind,
        MobileKeymapControlKind::KeyButton {
            label: "A".into(),
            shape: MobileKeymapButtonShape::Circle,
            action: MobileKeymapAction::GamepadButton {
                button_mask: 0x1000,
            },
            toggle_hold: false,
        }
    );

    // Rejections: bad schema version, NaN, duplicate ID, unknown key, invalid radial slice count, >48 controls, >256 KiB JSON
    let mut bad_ver = presets[0].clone();
    bad_ver.schema_version = 99;
    assert!(matches!(
        validate_keymap_profile(bad_ver),
        Err(MobileError::InvalidArgument { .. })
    ));

    let mut nan_ctrl = presets[0].clone();
    nan_ctrl.controls[0].x = f32::NAN;
    assert!(matches!(
        validate_keymap_profile(nan_ctrl),
        Err(MobileError::InvalidArgument { .. })
    ));

    let mut dup_id = presets[0].clone();
    dup_id.controls[1].id = dup_id.controls[0].id.clone();
    assert!(matches!(
        validate_keymap_profile(dup_id),
        Err(MobileError::InvalidArgument { .. })
    ));

    let bad_radial = MobileKeymapProfile {
        schema_version: KEYMAP_SCHEMA_VERSION,
        id: "bad-radial".into(),
        name: "Bad Radial".into(),
        description: None,
        host_id: None,
        controls: vec![MobileKeymapControl {
            id: "r1".into(),
            x: 0.5,
            y: 0.5,
            size: 0.12,
            opacity: 0.7,
            kind: MobileKeymapControlKind::RadialMenu {
                label: "Wheel".into(),
                slices: vec![MobileKeymapRadialSlice {
                    label: "OnlyOne".into(),
                    action: MobileKeymapAction::KeyChord {
                        keys: vec!["1".into()],
                    },
                }],
            },
        }],
        updated_at: "2026-12-30T00:00:00Z".into(),
    };
    assert!(matches!(
        validate_keymap_profile(bad_radial),
        Err(MobileError::InvalidArgument { .. })
    ));

    let too_many_controls = MobileKeymapProfile {
        schema_version: KEYMAP_SCHEMA_VERSION,
        id: "too-many".into(),
        name: "Too Many".into(),
        description: None,
        host_id: None,
        controls: (0..=MAX_KEYMAP_CONTROLS)
            .map(|i| MobileKeymapControl {
                id: format!("c-{i}"),
                x: 0.5,
                y: 0.5,
                size: 0.08,
                opacity: 0.7,
                kind: MobileKeymapControlKind::KeyButton {
                    label: "A".into(),
                    shape: MobileKeymapButtonShape::Circle,
                    action: MobileKeymapAction::KeyChord {
                        keys: vec!["a".into()],
                    },
                    toggle_hold: false,
                },
            })
            .collect(),
        updated_at: "2026-12-30T00:00:00Z".into(),
    };
    assert!(matches!(
        validate_keymap_profile(too_many_controls),
        Err(MobileError::InvalidArgument { .. })
    ));

    let huge_json = " ".repeat(MAX_KEYMAP_JSON_BYTES + 1);
    assert!(matches!(
        import_keymap_profile_json(huge_json),
        Err(MobileError::InvalidArgument { .. })
    ));
}

#[test]
fn mobile_clipboard_image_rgba_sha256_echo_suppression() {
    let mut rgba = vec![0u8; 4 * 4 * 4];
    for (i, b) in rgba.iter_mut().enumerate() {
        *b = ((i * 37) % 251) as u8;
    }
    let img = encode_rgba_to_clipboard_png(4, 4, &rgba).expect("encode test PNG");
    let hash1 =
        hash_clipboard_image_rgba_sha256(img.png_bytes.clone()).expect("hash valid PNG");
    assert_eq!(hash1.len(), 64);
    assert!(hash1.bytes().all(|b| b.is_ascii_hexdigit()));

    // Same RGBA pixels re-encoded with identical helper produce exact deterministic digest
    let img2 = encode_rgba_to_clipboard_png(4, 4, &rgba).expect("re-encode test PNG");
    let hash2 = hash_clipboard_image_rgba_sha256(img2.png_bytes).expect("hash second PNG");
    assert_eq!(hash1, hash2);

    // Invalid / truncated PNG fails cleanly with InvalidArgument
    assert!(matches!(
        hash_clipboard_image_rgba_sha256(vec![1, 2, 3, 4]),
        Err(MobileError::InvalidArgument { .. })
    ));
}

#[test]
fn mobile_i18n_76_mobile_keys_across_all_12_locales() {
    const PLAIN_KEYS: &[&str] = &[
        "mobile.nav.mission_control",
        "mobile.nav.companion",
        "mobile.nav.settings",
        "mobile.nav.language",
        "mobile.nav.language_picker_title",
        "mobile.input.trackpad",
        "mobile.input.direct_touch",
        "mobile.input.virtual_mouse",
        "mobile.input.keyboard",
        "mobile.input.mode_input",
        "mobile.input.mode_shortcuts",
        "mobile.input.mode_pc_keys",
        "mobile.input.mouse_lmb",
        "mobile.input.mouse_mmb",
        "mobile.input.mouse_rmb",
        "mobile.input.drag_lock",
        "mobile.input.drag_lock_active",
        "mobile.input.scroll_strip",
        "mobile.input.view_only_banner",
        "mobile.input.pointer_captured",
        "mobile.input.pointer_release_hint",
        "mobile.keymap.title",
        "mobile.keymap.edit_layout",
        "mobile.keymap.done_editing",
        "mobile.keymap.profiles",
        "mobile.keymap.new_profile",
        "mobile.keymap.import_profile",
        "mobile.keymap.export_profile",
        "mobile.keymap.add_control",
        "mobile.keymap.delete_control",
        "mobile.keymap.control_wasd",
        "mobile.keymap.control_analog_stick",
        "mobile.keymap.control_dpad",
        "mobile.keymap.control_key_button",
        "mobile.keymap.control_radial_menu",
        "mobile.keymap.control_touch_look",
        "mobile.keymap.prop_opacity",
        "mobile.keymap.prop_size",
        "mobile.keymap.prop_sensitivity",
        "mobile.keymap.prop_invert_y",
        "mobile.keymap.prop_label",
        "mobile.peripherals.stylus_connected",
        "mobile.session.scale_fit",
        "mobile.session.scale_fill",
        "mobile.session.monitors",
        "mobile.session.match_mobile_display",
        "mobile.session.clipboard_sync",
        "mobile.session.clipboard_send_photo",
        "mobile.session.files_and_browser",
        "mobile.session.upload_from_device",
        "mobile.session.remote_shell",
        "mobile.session.annotations_and_chat",
        "mobile.session.low_bandwidth_abr",
        "mobile.qr.scan_qr",
        "mobile.qr.camera_permission_denied",
        "mobile.qr.open_settings",
        "mobile.qr.expired_link_warning",
        "mobile.vault.unlock_with_biometrics",
        "mobile.vault.locked_title",
        "mobile.vault.biometric_invalidated_recovery",
        "mobile.companion.empty_title",
        "mobile.companion.empty_subtitle",
        "mobile.companion.pair_desktop",
        "mobile.companion.paired_desktops",
        "mobile.companion.desktop_vault_locked",
        "mobile.companion.ghost_preview_badge",
        "mobile.companion.approve",
        "mobile.companion.deny",
        "mobile.companion.stop_all_runs",
        "mobile.companion.notif_approval_title",
        "mobile.companion.notif_watcher_title",
    ];
    // 71 plain + 3 formatted + 2 plural = 76 total mobile.* keys
    assert_eq!(PLAIN_KEYS.len() + 3 + 2, 76);

    let locales = i18n_supported_locales("en".into());
    assert_eq!(locales.len(), 12);

    for loc in &locales {
        for &key in PLAIN_KEYS {
            let val = i18n_t(loc.bcp47.clone(), key.into())
                .unwrap_or_else(|e| panic!("Missing key {key} in {}: {e}", loc.bcp47));
            assert!(!val.trim().is_empty(), "Empty value for {key} in {}", loc.bcp47);
        }

        let ctrl = i18n_t_fmt(
            loc.bcp47.clone(),
            "mobile.peripherals.controller_connected".into(),
            vec![MobileKeyValueArg {
                key: "name".into(),
                value: "Xbox Wireless".into(),
            }],
        )
        .unwrap();
        assert!(ctrl.contains("Xbox Wireless") && !ctrl.contains("{name}"));

        let keep = i18n_t_fmt(
            loc.bcp47.clone(),
            "mobile.session.display_keep_countdown".into(),
            vec![MobileKeyValueArg {
                key: "seconds".into(),
                value: "12".into(),
            }],
        )
        .unwrap();
        assert!(keep.contains("12") && !keep.contains("{seconds}"));

        let role = i18n_t_fmt(
            loc.bcp47.clone(),
            "mobile.qr.role_advisory_badge".into(),
            vec![MobileKeyValueArg {
                key: "role".into(),
                value: "View-Only".into(),
            }],
        )
        .unwrap();
        assert!(role.contains("View-Only") && !role.contains("{role}"));

        for count in [1u64, 2, 5] {
            let q = i18n_t_plural(
                loc.bcp47.clone(),
                "mobile.session.share_queue_ready".into(),
                count,
                vec![],
            )
            .unwrap();
            assert!(q.contains(&count.to_string()) && !q.contains("{count}"));

            let p = i18n_t_plural(
                loc.bcp47.clone(),
                "mobile.companion.pending_approvals".into(),
                count,
                vec![],
            )
            .unwrap();
            assert!(p.contains(&count.to_string()) && !p.contains("{count}"));
        }
    }

    // Verify genuine Slavic 3-way differentiation on Polish plurals
    let pl1 = i18n_t_plural("pl".into(), "mobile.companion.pending_approvals".into(), 1, vec![]).unwrap();
    let pl2 = i18n_t_plural("pl".into(), "mobile.companion.pending_approvals".into(), 2, vec![]).unwrap();
    let pl5 = i18n_t_plural("pl".into(), "mobile.companion.pending_approvals".into(), 5, vec![]).unwrap();
    assert_ne!(pl1, pl2);
    assert_ne!(pl2, pl5);
}

#[test]
fn mobile_i18n_all_425_mobile_and_shared_common_keys_across_all_12_locales() {
    use versyxdesk_core::i18n::MsgKey;

    const SHARED_COMMON_KEYS: &[&str] = &[
        "common.on",
        "common.off",
        "common.cancel",
        "common.close",
        "common.done",
        "common.copy",
        "common.copied",
        "common.retry",
        "common.apply",
        "common.refresh",
        "common.password",
        "common.save",
        "common.clear",
        "common.send",
        "common.delete",
        "common.rename",
        "common.create",
        "common.approve",
        "common.deny",
        "common.restart",
        "common.paste",
        "common.connecting_host",
        "common.reconnecting_host",
        "common.disconnected_host",
        "common.online",
        "common.sleeping",
        "common.offline",
        "common.connected",
        "common.connecting",
        "common.reconnecting",
        "common.disconnected",
        "common.reconnect",
        "common.disconnect",
        "common.untagged",
        "common.token_role.owner",
        "common.token_role.support_guest",
        "common.token_role.ai_agent",
        "common.token_role.view_only",
        "common.token_role.custom",
    ];
    assert_eq!(SHARED_COMMON_KEYS.len(), 39);

    let mobile_keys: Vec<&str> = MsgKey::ALL
        .iter()
        .map(|k| k.key())
        .filter(|s| s.starts_with("mobile."))
        .collect();
    assert_eq!(
        mobile_keys.len(),
        425,
        "Expected exactly 425 mobile.* keys in versyxdesk-core to match Swift MobileI18nKey"
    );

    const PLURAL_MOBILE_KEYS: &[&str] = &[
        "mobile.session.share_queue_ready",
        "mobile.companion.pending_approvals",
        "mobile.hosts.backup_imported_count",
        "mobile.backup.skipped_sandbox",
        "mobile.backup.restored_count",
        "mobile.companion.steps_count",
        "mobile.companion.actions_count",
        "mobile.companion.playbook_steps_progress",
    ];

    let locales = i18n_supported_locales("en".into());
    assert_eq!(locales.len(), 12);

    for loc in &locales {
        for &key in &mobile_keys {
            if PLURAL_MOBILE_KEYS.contains(&key) {
                let extra = if key == "mobile.companion.playbook_steps_progress" {
                    vec![MobileKeyValueArg {
                        key: "done".into(),
                        value: "2".into(),
                    }]
                } else {
                    vec![]
                };
                for count in [1u64, 2, 5] {
                    let rendered =
                        i18n_t_plural(loc.bcp47.clone(), key.into(), count, extra.clone())
                            .unwrap_or_else(|e| {
                                panic!("Missing plural {key} in {}: {e}", loc.bcp47)
                            });
                    assert!(
                        !rendered.trim().is_empty() && !rendered.contains("{count}"),
                        "Bad plural output for {key} ({count}) in {}: {rendered}",
                        loc.bcp47
                    );
                }
            } else {
                let rendered = i18n_t(loc.bcp47.clone(), key.into())
                    .unwrap_or_else(|e| panic!("Missing {key} in {}: {e}", loc.bcp47));
                assert!(
                    !rendered.trim().is_empty(),
                    "Empty value for {key} in {}",
                    loc.bcp47
                );
            }
        }

        for &key in SHARED_COMMON_KEYS {
            let rendered = i18n_t(loc.bcp47.clone(), key.into())
                .unwrap_or_else(|e| panic!("Missing shared {key} in {}: {e}", loc.bcp47));
            assert!(
                !rendered.trim().is_empty(),
                "Empty shared value for {key} in {}",
                loc.bcp47
            );
        }
    }

    // Spot-check Spanish translations across previously untranslated screens (Vault, Add PC, Controls, Companion)
    for key in [
        "mobile.hosts.security_vault",
        "mobile.hosts.backup_restore",
        "mobile.hosts.add_windows_pc",
        "mobile.vault.lock_app_now",
        "mobile.backup.create_backup",
        "mobile.session.touch_mode",
        "mobile.session.power_options",
        "mobile.companion.new_thread",
    ] {
        let en = i18n_t("en".into(), key.into()).unwrap();
        let es = i18n_t("es".into(), key.into()).unwrap();
        assert_ne!(
            en, es,
            "Spanish translation for {key} must differ from English baseline ({en})"
        );
    }
}

#[derive(Default)]
struct RecordingTransferState {
    progress: Vec<(u64, u64, u64)>,
    completed: Vec<(u64, Option<String>, Option<String>)>,
    failed: Vec<(u64, bool, String)>,
}

struct RecordingTransferObserver {
    state: Mutex<RecordingTransferState>,
}

impl RecordingTransferObserver {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(RecordingTransferState::default()),
        })
    }
}

impl MobileFileTransferObserver for RecordingTransferObserver {
    fn on_progress(&self, transfer_id: u64, bytes_transferred: u64, total_bytes: u64) {
        self.state
            .lock()
            .unwrap()
            .progress
            .push((transfer_id, bytes_transferred, total_bytes));
    }

    fn on_completed(
        &self,
        transfer_id: u64,
        saved_path: Option<String>,
        sha256_hex: Option<String>,
    ) {
        self.state
            .lock()
            .unwrap()
            .completed
            .push((transfer_id, saved_path, sha256_hex));
    }

    fn on_failed(&self, transfer_id: u64, cancelled: bool, detail: String) {
        self.state
            .lock()
            .unwrap()
            .failed
            .push((transfer_id, cancelled, detail));
    }
}

#[tokio::test]
async fn mobile_native_v2_loopback_chunked_transfers_resume_file_browser_and_annotations() {
    init_mobile_core();
    let dir = unique_temp_dir("m27-native-v2-power-user");
    let (cert_der, key_der, cert_fp_hex) = load_or_generate_host_cert(&dir.0).expect("gen cert");
    let cert_fp = cert_sha256_bytes(&cert_der);
    let tls_cfg = build_server_tls_config(cert_der, key_der).expect("tls server cfg");
    let acceptor = TlsAcceptor::from(tls_cfg);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr: SocketAddr = listener.local_addr().unwrap();
    let token = "VXD-DEMO-M27-7777".to_string();

    // Prepare 320 KiB deterministic payload spanning 2 x 256 KiB chunks (256 KiB + 64 KiB)
    let total_size = FILE_CHUNK_SIZE + 65_536;
    let payload_bytes: Vec<u8> = (0..total_size).map(|i| ((i * 31 + 7) % 251) as u8).collect();
    let prefix_sha = {
        let mut h = IncrementalSha256::new();
        h.update(&payload_bytes[..FILE_CHUNK_SIZE]);
        h.finalize_hex()
    };
    let full_sha = {
        let mut h = IncrementalSha256::new();
        h.update(&payload_bytes);
        h.finalize_hex()
    };

    let saw_stroke = Arc::new(Mutex::new(false));
    let saw_upload_resume_offset = Arc::new(Mutex::new(Vec::<u64>::new()));
    let saw_download_resume_req = Arc::new(Mutex::new(None::<u64>));
    let saw_cancel = Arc::new(Mutex::new(false));

    let srv_token = token.clone();
    let srv_payload = payload_bytes.clone();
    let srv_prefix_sha = prefix_sha.clone();
    let srv_full_sha = full_sha.clone();
    let srv_stroke = saw_stroke.clone();
    let srv_up_offsets = saw_upload_resume_offset.clone();
    let srv_dn_resume = saw_download_resume_req.clone();
    let srv_cancel = saw_cancel.clone();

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

        let client_auth = match read_native_message_with_limit(&mut tls, 8192).await.unwrap() {
            NativeMessage::ClientAuth(a) => a,
            other => panic!("expected ClientAuth, got {other:?}"),
        };
        assert!(verify_client_auth_hmac(
            &srv_token,
            &cert_fp,
            &server_nonce,
            &client_auth.client_nonce,
            &client_auth.hmac_sha256,
        ));
        let server_hmac =
            compute_server_auth_hmac(&srv_token, &cert_fp, &server_nonce, &client_auth.client_nonce);
        write_native_message(
            &mut tls,
            &NativeMessage::AuthResult(AuthResultPayload {
                ok: true,
                message: "ok".into(),
                server_hmac,
                host_name: "M27-HOST".into(),
                host_version: "0.2.2".into(),
                width: 1280,
                height: 720,
                clipboard_image_supported: true,
                multi_monitor_supported: true,
                file_transfer_v2_supported: true,
                max_chunked_file_bytes: MAX_CHUNKED_FILE_BYTES,
                power_actions_supported: true,
                power_actions_allowed: true,
                display_resize_supported: true,
                display_resize_allowed: true,
                privacy_curtain_supported: true,
                privacy_curtain_allowed: true,
                token_label: Some("Owner".into()),
                token_role: Some(versyxdesk_core::desktop::native_proto::TokenRole::Owner),
                input_allowed: Some(true),
                clipboard_allowed: Some(true),
                files_allowed: Some(true),
                relative_mouse_supported: true,
                pen_input_supported: true,
                precision_gesture_supported: true,
                annotations_supported: true,
                annotations_allowed: true,
                support_chat_supported: true,
                support_chat_allowed: true,
                remote_shell_supported: true,
                remote_shell_allowed: true,
                file_browser_supported: true,
                file_browser_allowed: true,
                touch_input_supported: true,
                gamepad_supported: true,
                gamepad_allowed: true,
                gamepad_driver_available: true,
                mobile_abr_supported: true,
                ..Default::default()
            }),
        )
        .await
        .unwrap();

        let mut active_upload_id: Option<u64> = None;
        while let Ok(msg) = read_native_message(&mut tls).await {
            match msg {
                NativeMessage::AnnotationEvent(AnnotationEventPayload::StrokeSegment {
                    stroke_id,
                    points,
                    finished,
                    ..
                }) => {
                    if stroke_id == 77 && points.len() == 2 && finished {
                        *srv_stroke.lock().unwrap() = true;
                    }
                }
                NativeMessage::FileBrowserRequest(req) => {
                    let resp = match req.op {
                        FileBrowserOp::CreateDir { parent_path, name } => {
                            FileBrowserResponsePayload {
                                request_id: req.request_id,
                                ok: true,
                                allowed: true,
                                roots: vec![],
                                current_path: Some(format!("{parent_path}\\{name}")),
                                parent_path: Some(parent_path),
                                entries: vec![],
                                walk_files: vec![],
                                walk_empty_dirs: vec![],
                                walk_cursor: None,
                                next_cursor: None,
                                total_walk_bytes: 0,
                                truncated: false,
                                message: Some("Directory created".into()),
                                error: None,
                            }
                        }
                        FileBrowserOp::Rename { path, new_name } => FileBrowserResponsePayload {
                            request_id: req.request_id,
                            ok: true,
                            allowed: true,
                            roots: vec![],
                            current_path: Some(format!("{path}->{new_name}")),
                            parent_path: None,
                            entries: vec![],
                            walk_files: vec![],
                            walk_empty_dirs: vec![],
                            walk_cursor: None,
                            next_cursor: None,
                            total_walk_bytes: 0,
                            truncated: false,
                            message: Some("Renamed".into()),
                            error: None,
                        },
                        FileBrowserOp::Delete { .. } => FileBrowserResponsePayload {
                            request_id: req.request_id,
                            ok: true,
                            allowed: true,
                            roots: vec![],
                            current_path: None,
                            parent_path: None,
                            entries: vec![],
                            walk_files: vec![],
                            walk_empty_dirs: vec![],
                            walk_cursor: None,
                            next_cursor: None,
                            total_walk_bytes: 0,
                            truncated: false,
                            message: Some("Deleted".into()),
                            error: None,
                        },
                        FileBrowserOp::WalkFolder {
                            folder_name,
                            cursor,
                            ..
                        } => FileBrowserResponsePayload {
                            request_id: req.request_id,
                            ok: true,
                            allowed: true,
                            roots: vec![],
                            current_path: Some(folder_name),
                            parent_path: None,
                            entries: vec![],
                            walk_files: vec![RemoteWalkFileEntry {
                                relative_path: "sub/doc.bin".into(),
                                size: 1024,
                                modified_ms: 1_700_000_000_000,
                            }],
                            walk_empty_dirs: vec!["sub/empty".into()],
                            walk_cursor: Some(cursor),
                            next_cursor: Some(cursor + 1),
                            total_walk_bytes: 1024,
                            truncated: true,
                            message: None,
                            error: None,
                        },
                        _ => continue,
                    };
                    write_native_message(&mut tls, &NativeMessage::FileBrowserResponse(resp))
                        .await
                        .unwrap();
                }
                NativeMessage::FileTransferBegin(req) => match req.direction {
                    FileTransferDirection::Upload => {
                        active_upload_id = Some(req.transfer_id);
                        if req.filename == "upload-shrink.bin" {
                            // Delay slightly so client test can truncate local file before chunk 0 read
                            tokio::time::sleep(Duration::from_millis(80)).await;
                            write_native_message(
                                &mut tls,
                                &NativeMessage::FileTransferEvent(FileTransferEventPayload {
                                    transfer_id: req.transfer_id,
                                    direction: FileTransferDirection::Upload,
                                    phase: FileTransferPhase::Accepted,
                                    filename: req.filename,
                                    bytes_transferred: 0,
                                    total_bytes: req.total_bytes,
                                    sha256: None,
                                    saved_path: None,
                                    error: None,
                                    resume_offset: Some(0),
                                    resume_prefix_sha256: None,
                                }),
                            )
                            .await
                            .unwrap();
                        } else {
                            // Request chunk-aligned resume from 256 KiB with matching prefix SHA-256!
                            write_native_message(
                                &mut tls,
                                &NativeMessage::FileTransferEvent(FileTransferEventPayload {
                                    transfer_id: req.transfer_id,
                                    direction: FileTransferDirection::Upload,
                                    phase: FileTransferPhase::Accepted,
                                    filename: req.filename,
                                    bytes_transferred: FILE_CHUNK_SIZE as u64,
                                    total_bytes: req.total_bytes,
                                    sha256: None,
                                    saved_path: None,
                                    error: None,
                                    resume_offset: Some(FILE_CHUNK_SIZE as u64),
                                    resume_prefix_sha256: Some(srv_prefix_sha.clone()),
                                }),
                            )
                            .await
                            .unwrap();
                        }
                    }
                    FileTransferDirection::Download => {
                        if req.filename == "stall-cancel.bin" {
                            // Accept and intentionally stall so client cancel_file_transfer fires
                            write_native_message(
                                &mut tls,
                                &NativeMessage::FileTransferEvent(FileTransferEventPayload {
                                    transfer_id: req.transfer_id,
                                    direction: FileTransferDirection::Download,
                                    phase: FileTransferPhase::Accepted,
                                    filename: req.filename,
                                    bytes_transferred: 0,
                                    total_bytes: 1_048_576,
                                    sha256: None,
                                    saved_path: None,
                                    error: None,
                                    resume_offset: Some(0),
                                    resume_prefix_sha256: None,
                                }),
                            )
                            .await
                            .unwrap();
                        } else if req.filename == "missing-sha.bin" {
                            // Fail-closed test: emit Completed without sha256 digest
                            let small = b"hello world".to_vec();
                            write_native_message(
                                &mut tls,
                                &NativeMessage::FileTransferEvent(FileTransferEventPayload {
                                    transfer_id: req.transfer_id,
                                    direction: FileTransferDirection::Download,
                                    phase: FileTransferPhase::Accepted,
                                    filename: req.filename.clone(),
                                    bytes_transferred: 0,
                                    total_bytes: small.len() as u64,
                                    sha256: None,
                                    saved_path: None,
                                    error: None,
                                    resume_offset: Some(0),
                                    resume_prefix_sha256: None,
                                }),
                            )
                            .await
                            .unwrap();
                            write_native_message(
                                &mut tls,
                                &NativeMessage::FileChunkData(FileChunkPayload {
                                    transfer_id: req.transfer_id,
                                    seq: 0,
                                    offset: 0,
                                    eof: true,
                                    data: small.clone(),
                                }),
                            )
                            .await
                            .unwrap();
                            write_native_message(
                                &mut tls,
                                &NativeMessage::FileTransferEvent(FileTransferEventPayload {
                                    transfer_id: req.transfer_id,
                                    direction: FileTransferDirection::Download,
                                    phase: FileTransferPhase::Completed,
                                    filename: req.filename,
                                    bytes_transferred: small.len() as u64,
                                    total_bytes: small.len() as u64,
                                    sha256: None,
                                    saved_path: None,
                                    error: None,
                                    resume_offset: None,
                                    resume_prefix_sha256: None,
                                }),
                            )
                            .await
                            .unwrap();
                        } else {
                            *srv_dn_resume.lock().unwrap() = req.resume_offset;
                            let resume_off = req.resume_offset.unwrap_or(0);
                            assert_eq!(resume_off, FILE_CHUNK_SIZE as u64);
                            assert_eq!(
                                req.resume_prefix_sha256.as_deref(),
                                Some(srv_prefix_sha.as_str())
                            );
                            write_native_message(
                                &mut tls,
                                &NativeMessage::FileTransferEvent(FileTransferEventPayload {
                                    transfer_id: req.transfer_id,
                                    direction: FileTransferDirection::Download,
                                    phase: FileTransferPhase::Accepted,
                                    filename: req.filename.clone(),
                                    bytes_transferred: resume_off,
                                    total_bytes: srv_payload.len() as u64,
                                    sha256: None,
                                    saved_path: None,
                                    error: None,
                                    resume_offset: Some(resume_off),
                                    resume_prefix_sha256: None,
                                }),
                            )
                            .await
                            .unwrap();
                            // Send only remaining 64 KiB chunk after 256 KiB resume offset
                            write_native_message(
                                &mut tls,
                                &NativeMessage::FileChunkData(FileChunkPayload {
                                    transfer_id: req.transfer_id,
                                    seq: 1,
                                    offset: resume_off,
                                    eof: true,
                                    data: srv_payload[resume_off as usize..].to_vec(),
                                }),
                            )
                            .await
                            .unwrap();
                            write_native_message(
                                &mut tls,
                                &NativeMessage::FileTransferEvent(FileTransferEventPayload {
                                    transfer_id: req.transfer_id,
                                    direction: FileTransferDirection::Download,
                                    phase: FileTransferPhase::Completed,
                                    filename: req.filename,
                                    bytes_transferred: srv_payload.len() as u64,
                                    total_bytes: srv_payload.len() as u64,
                                    sha256: Some(srv_full_sha.clone()),
                                    saved_path: None,
                                    error: None,
                                    resume_offset: None,
                                    resume_prefix_sha256: None,
                                }),
                            )
                            .await
                            .unwrap();
                        }
                    }
                },
                NativeMessage::FileChunkUpload(chunk) => {
                    srv_up_offsets.lock().unwrap().push(chunk.offset);
                    if chunk.eof && Some(chunk.transfer_id) == active_upload_id {
                        assert_eq!(chunk.offset, FILE_CHUNK_SIZE as u64);
                        assert_eq!(chunk.data, srv_payload[FILE_CHUNK_SIZE..]);
                        write_native_message(
                            &mut tls,
                            &NativeMessage::FileTransferEvent(FileTransferEventPayload {
                                transfer_id: chunk.transfer_id,
                                direction: FileTransferDirection::Upload,
                                phase: FileTransferPhase::Completed,
                                filename: "upload.bin".into(),
                                bytes_transferred: srv_payload.len() as u64,
                                total_bytes: srv_payload.len() as u64,
                                sha256: Some(srv_full_sha.clone()),
                                saved_path: Some(r"C:\Transfers\upload.bin".into()),
                                error: None,
                                resume_offset: None,
                                resume_prefix_sha256: None,
                            }),
                        )
                        .await
                        .unwrap();
                    }
                }
                NativeMessage::FileTransferCancel(_) => {
                    *srv_cancel.lock().unwrap() = true;
                }
                _ => {}
            }
        }
    });

    let observer = RecordingSessionObserver::new();
    let session = MobileDesktopSession::connect(
        MobileHostConfig {
            protocol: MobileProtocol::Native,
            hostname: "127.0.0.1".into(),
            port: addr.port(),
            name: Some("M27 Loopback".into()),
            username: None,
            password: Some(token),
            domain: None,
            rdp_security: MobileRdpSecurity::Any,
            ignore_cert: false,
            pinned_cert_sha256: Some(cert_fp_hex),
            transport_mode: MobileTransportMode::Tcp,
            width: 1280,
            height: 720,
            dpi: 96,
            enable_audio: false,
            ssh_tunnel: None,
            client_name: Some("M27 Test Client".into()),
            hardware_video_h264: false,
            hardware_video_hevc: false,
            multi_monitor_video: false,
            initial_video_config: None,
            auto_reconnect: false,
            enable_touch_input: true,
            enable_gamepad: true,
            enable_mobile_abr: true,
        },
        observer.clone(),
    )
    .expect("connect mobile session");

    observer
        .wait_for(Duration::from_secs(5), |s| s.ready.is_some())
        .await;

    // 1. Freehand drawing annotation stroke (0x39 StrokeSegment; empty non-final ignored)
    assert!(!session.send_annotation_stroke(76, 0, 0x22C55E, 4, vec![], false));
    assert!(session.send_annotation_stroke(
        77,
        0,
        0x22C55E,
        4,
        vec![
            MobileAnnotationPoint { x: 100, y: 120 },
            MobileAnnotationPoint { x: 240, y: 260 },
        ],
        true,
    ));

    // 2. Remote File Browser mutations + WalkFolder (0x3D/0x4B)
    let created = session
        .create_remote_dir(r"C:\Work".into(), "Logs".into())
        .await
        .expect("create_remote_dir");
    assert!(created.ok && created.current_path.as_deref() == Some(r"C:\Work\Logs"));

    let renamed = session
        .rename_remote_entry(r"C:\Work\Logs".into(), "Archive".into())
        .await
        .expect("rename_remote_entry");
    assert!(renamed.ok && renamed.message.as_deref() == Some("Renamed"));

    let deleted = session
        .delete_remote_entry(r"C:\Work\Archive".into())
        .await
        .expect("delete_remote_entry");
    assert!(deleted.ok && deleted.message.as_deref() == Some("Deleted"));

    let walked = session
        .walk_remote_folder(Some(r"C:\Work".into()), "Bundle".into(), 0, 100)
        .await
        .expect("walk_remote_folder");
    assert!(walked.ok && walked.truncated);
    assert_eq!(walked.next_cursor, Some(1));
    assert_eq!(walked.walk_files.len(), 1);
    assert_eq!(walked.walk_files[0].relative_path, "sub/doc.bin");
    assert_eq!(walked.walk_empty_dirs, vec!["sub/empty"]);

    // 3. Resumable chunked upload (320 KiB file, host accepts resume at 256 KiB!)
    let upload_src = dir.0.join("upload.bin");
    std::fs::write(&upload_src, &payload_bytes).unwrap();
    let up_obs = RecordingTransferObserver::new();
    let up_tid = session.allocate_transfer_id();
    let up_res = session
        .upload_file_chunked(
            up_tid,
            upload_src.to_string_lossy().into_owned(),
            "upload.bin".into(),
            None,
            None,
            Some(up_obs.clone()),
        )
        .await
        .expect("resumed chunked upload");
    assert_eq!(up_res.transfer_id, up_tid);
    assert_eq!(up_res.total_bytes, payload_bytes.len() as u64);
    assert_eq!(up_res.resumed_from_bytes, FILE_CHUNK_SIZE as u64);
    assert_eq!(up_res.sha256_hex.as_deref(), Some(full_sha.as_str()));
    assert_eq!(*saw_upload_resume_offset.lock().unwrap(), vec![FILE_CHUNK_SIZE as u64]);
    assert_eq!(up_obs.state.lock().unwrap().completed.len(), 1);

    // 4. Resumable chunked download (pre-seed 256 KiB `.vxdpart` staging file -> resumes cleanly)
    let dl_dest = dir.0.join("downloaded.bin");
    let dl_part = dir.0.join("downloaded.bin.vxdpart");
    std::fs::write(&dl_part, &payload_bytes[..FILE_CHUNK_SIZE]).unwrap();
    let dl_obs = RecordingTransferObserver::new();
    let dl_tid = session.allocate_transfer_id();
    let dl_res = session
        .download_file_chunked(
            dl_tid,
            "remote.bin".into(),
            None,
            dl_dest.to_string_lossy().into_owned(),
            Some(dl_obs.clone()),
        )
        .await
        .expect("resumed chunked download");
    assert_eq!(dl_res.resumed_from_bytes, FILE_CHUNK_SIZE as u64);
    assert_eq!(dl_res.sha256_hex.as_deref(), Some(full_sha.as_str()));
    assert_eq!(*saw_download_resume_req.lock().unwrap(), Some(FILE_CHUNK_SIZE as u64));
    assert!(!dl_part.exists(), ".vxdpart must be atomically renamed on completion");
    assert_eq!(std::fs::read(&dl_dest).unwrap(), payload_bytes);
    assert_eq!(dl_obs.state.lock().unwrap().completed.len(), 1);

    // 5. Cancel active chunked download cleanly
    let cancel_dest = dir.0.join("cancelled.bin");
    let cancel_obs = RecordingTransferObserver::new();
    let cancel_tid = session.allocate_transfer_id();
    let sess_cancel = session.clone();
    let cancel_trigger = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(120)).await;
        sess_cancel.cancel_file_transfer(cancel_tid).unwrap();
    });
    let cancel_err = session
        .download_file_chunked(
            cancel_tid,
            "stall-cancel.bin".into(),
            None,
            cancel_dest.to_string_lossy().into_owned(),
            Some(cancel_obs.clone()),
        )
        .await
        .unwrap_err();
    cancel_trigger.await.unwrap();
    assert!(matches!(cancel_err, MobileError::Disconnected { .. }));
    {
        let st = cancel_obs.state.lock().unwrap();
        assert_eq!(st.failed.len(), 1);
        assert!(st.failed[0].1, "expected cancelled == true");
    }

    // 6. Regression (Blocker): mid-transfer upload truncation aborts cleanly with Conflict (never spins)
    let shrink_src = dir.0.join("upload-shrink.bin");
    std::fs::write(&shrink_src, vec![0xABu8; 4096]).unwrap();
    let shrink_obs = RecordingTransferObserver::new();
    let shrink_tid = session.allocate_transfer_id();
    let shrink_path_bg = shrink_src.clone();
    let shrinker = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(30)).await;
        std::fs::write(&shrink_path_bg, b"tiny").unwrap();
    });
    let shrink_err = session
        .upload_file_chunked(
            shrink_tid,
            shrink_src.to_string_lossy().into_owned(),
            "upload-shrink.bin".into(),
            None,
            None,
            Some(shrink_obs.clone()),
        )
        .await
        .unwrap_err();
    shrinker.await.unwrap();
    assert!(matches!(shrink_err, MobileError::Conflict { .. }));
    {
        let st = shrink_obs.state.lock().unwrap();
        assert_eq!(st.failed.len(), 1);
        assert!(!st.failed[0].1);
    }

    // 7. Regression (Warning 2): download Completed with sha256: None fails closed & deletes `.vxdpart`
    let missing_sha_dest = dir.0.join("missing-sha.bin");
    let missing_sha_part = dir.0.join("missing-sha.bin.vxdpart");
    let missing_obs = RecordingTransferObserver::new();
    let missing_tid = session.allocate_transfer_id();
    let missing_err = session
        .download_file_chunked(
            missing_tid,
            "missing-sha.bin".into(),
            None,
            missing_sha_dest.to_string_lossy().into_owned(),
            Some(missing_obs.clone()),
        )
        .await
        .unwrap_err();
    assert!(matches!(missing_err, MobileError::Internal { .. }));
    assert!(!missing_sha_dest.exists());
    assert!(
        !missing_sha_part.exists(),
        ".vxdpart must be cleaned up when Completed lacks sha256"
    );

    // Verify stroke & cancel arrived on wire
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(*saw_stroke.lock().unwrap());
    assert!(*saw_cancel.lock().unwrap());

    session.disconnect();
    server_task.abort();
}
