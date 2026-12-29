use crate::error::MobileError;
use crate::mobile_runtime;
use crate::types::{
    MobileActiveTransport, MobileActiveVideoCodec, MobileAnnotationStatus, MobileAudioPacket,
    MobileAudioStatus, MobileCursorShape, MobileDisplayModeResponse, MobileFileBrowserResponse,
    MobileFileTransferAck, MobileGamepadReport, MobileGamepadStatus, MobileHostConfig,
    MobileMonitorInfo, MobileMoveRect, MobilePenEvent, MobilePinchGesture, MobilePowerAction,
    MobilePowerActionResult, MobilePrivacyCurtainStatus, MobileProtocol, MobileRemoteFileEntry,
    MobileRemoteShellKind, MobileRgbaFrame, MobileSessionCapabilities, MobileSessionState,
    MobileShellEvent, MobileSupportChatMessage, MobileTelemetry, MobileTileOverlay,
    MobileTilePatch, MobileTouchContact, MobileVideoCodecConfig, MobileVideoCodecMode,
    MobileVideoCodecStatus, MobileVideoFrame,
};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{Notify, broadcast, mpsc, watch};
use versyxdesk_core::desktop::audio::SessionAudioPacket;
use versyxdesk_core::desktop::clipboard_image::decode_raw_png_to_clipboard_image;
use versyxdesk_core::desktop::direct_native::{
    AudioSinkSlot, CursorSinkSlot, DirectNativeEvent, DirectNativeHandle, ExternalVideoConfig,
    GamepadStatusSinkSlot, NativeClientOptions, RawVideoFrame, RawVideoSinkSlot,
    RemoteShellUpdate, ShellSinkSlot, TileOverlaySinkSlot, connect_direct_native_with_options,
};
use versyxdesk_core::desktop::direct_rdp::{
    DirectRdpEvent, DirectRdpHandle, connect_direct_rdp_with_audio,
};
use versyxdesk_core::desktop::direct_vnc::{DirectVncEvent, DirectVncHandle, connect_direct_vnc};
use versyxdesk_core::desktop::keysyms::{
    hotkey_to_key_events, resolve_keysym, text_to_key_events,
};
use versyxdesk_core::desktop::native_proto::{
    AnnotationEventPayload, DisplayModeOp, FileBrowserOp, GamepadEventPayload, GamepadStatusKind,
    MAX_NATIVE_FILE_BYTES, ShellControlPayload, SupportChatMessagePayload, TouchEventPayload,
    VideoCodecConfigPayload,
};
use versyxdesk_core::desktop::reconnect::{
    AUTO_RECONNECT_MAX_ATTEMPTS, compute_reconnect_backoff_ms, is_non_recoverable_disconnect_error,
};
use versyxdesk_core::types::{HostConfig, NewlineMode};

const CONTROL_RPC_TIMEOUT: Duration = Duration::from_secs(12);
const POWER_RPC_TIMEOUT: Duration = Duration::from_secs(15);
const VIDEO_DECODE_STEPDOWN_THRESHOLD: u32 = 5;

/// Foreign callback trait implemented by iOS (`Swift`) and Android (`Kotlin`) clients to receive
/// remote desktop lifecycle updates, raw hardware-decodable H.264/HEVC frames, hybrid lossless
/// tile overlays, RGBA frames, audio packets, cursor updates, and control events.
#[uniffi::export(with_foreign)]
pub trait MobileSessionObserver: Send + Sync {
    fn on_state_changed(&self, state: MobileSessionState);
    fn on_ready(&self, caps: MobileSessionCapabilities);
    fn on_video_frame(&self, frame: MobileVideoFrame);
    fn on_tile_overlay(&self, overlay: MobileTileOverlay);
    fn on_rgba_frame(&self, frame: MobileRgbaFrame);
    fn on_cursor_shape(&self, cursor: MobileCursorShape);
    fn on_audio_packet(&self, packet: MobileAudioPacket);
    fn on_audio_status(&self, status: MobileAudioStatus);
    fn on_monitors_changed(
        &self,
        monitors: Vec<MobileMonitorInfo>,
        active_monitor: u32,
        width: u32,
        height: u32,
    );
    fn on_clipboard_text(&self, text: String);
    fn on_clipboard_image(&self, png_bytes: Vec<u8>, width: u32, height: u32);
    fn on_telemetry(&self, telemetry: MobileTelemetry);
    fn on_video_codec_status(&self, status: MobileVideoCodecStatus);
    fn on_gamepad_status(&self, status: MobileGamepadStatus);
    fn on_privacy_curtain_status(&self, status: MobilePrivacyCurtainStatus);
    fn on_annotation_status(&self, status: MobileAnnotationStatus);
    fn on_support_chat(&self, message: MobileSupportChatMessage);
    fn on_shell_event(&self, event: MobileShellEvent);
    fn on_file_transfer_ack(&self, ack: MobileFileTransferAck);
    fn on_display_mode_update(&self, response: MobileDisplayModeResponse);
    fn on_error(&self, message: String);
}

#[derive(Clone)]
enum ActiveSessionHandle {
    Native(Box<DirectNativeHandle>),
    Rdp(DirectRdpHandle),
    Vnc(DirectVncHandle),
}

impl ActiveSessionHandle {
    fn close(&self) {
        match self {
            Self::Native(h) => h.close(),
            Self::Rdp(h) => h.close(),
            Self::Vnc(h) => h.close(),
        }
    }
}

struct VideoDecodeTracker {
    config: MobileVideoCodecConfig,
    active_codec: MobileActiveVideoCodec,
    consecutive_errors: u32,
    h264_capable: bool,
}

struct AttemptOutcome {
    reached_ready: bool,
    last_error: Option<String>,
}

/// Cross-platform remote desktop session supporting Versyx Native v2 (TLS 1.3 + QUIC UDP w/ TCP
/// fallback, pinned cert verification, mutual HMAC, Knock-to-Connect, auto-reconnect), Direct RDP,
/// Direct VNC, and in-process SSH jump-host tunneling.
#[derive(uniffi::Object)]
pub struct MobileDesktopSession {
    active_handle: Arc<Mutex<Option<ActiveSessionHandle>>>,
    shutdown_tx: watch::Sender<bool>,
    network_wake: Arc<Notify>,
    video_tracker: Arc<Mutex<VideoDecodeTracker>>,
}

impl Drop for MobileDesktopSession {
    fn drop(&mut self) {
        let _ = self.shutdown_tx.send(true);
        self.network_wake.notify_waiters();
        if let Ok(mut guard) = self.active_handle.lock()
            && let Some(h) = guard.take()
        {
            h.close();
        }
    }
}

impl MobileDesktopSession {
    fn current_handle(&self) -> Option<ActiveSessionHandle> {
        self.active_handle
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn require_native_handle(&self) -> Result<DirectNativeHandle, MobileError> {
        match self.current_handle() {
            Some(ActiveSessionHandle::Native(h)) => Ok(*h),
            Some(_) => Err(MobileError::UnsupportedByHost {
                message: "This capability requires a Versyx Native v2 session.".into(),
            }),
            None => Err(MobileError::disconnected("Session is not currently connected.")),
        }
    }
}

#[uniffi::export(async_runtime = "tokio")]
impl MobileDesktopSession {
    /// Starts a new remote desktop session asynchronously and streams frames, audio, cursor, and
    /// lifecycle events to `observer`. Safe to invoke synchronously from iOS/Android UI threads.
    #[uniffi::constructor]
    pub fn connect(
        config: MobileHostConfig,
        observer: Arc<dyn MobileSessionObserver>,
    ) -> Result<Arc<Self>, MobileError> {
        versyxdesk_core::ensure_rustls_crypto_provider();
        let core_host = config.to_core_host_config()?;
        let initial_vcfg = config
            .initial_video_config
            .clone()
            .unwrap_or(MobileVideoCodecConfig {
                mode: if config.hardware_video_h264 || config.hardware_video_hevc {
                    MobileVideoCodecMode::Auto
                } else {
                    MobileVideoCodecMode::Tiles
                },
                max_bitrate_kbps: 0,
                lossless_text_refinement: true,
                hdr_tone_map: crate::types::MobileHdrToneMap::Aces,
                min_bitrate_kbps: 0,
                max_fps: 0,
                keyframe_interval_secs: 0,
                low_bandwidth_profile: config.enable_mobile_abr,
            });

        let active_handle = Arc::new(Mutex::new(None));
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let network_wake = Arc::new(Notify::new());
        let active_conn_id = Arc::new(AtomicU64::new(0));
        let video_tracker = Arc::new(Mutex::new(VideoDecodeTracker {
            config: initial_vcfg,
            active_codec: MobileActiveVideoCodec::Tiles,
            consecutive_errors: 0,
            h264_capable: config.hardware_video_h264,
        }));

        let session = Arc::new(Self {
            active_handle: active_handle.clone(),
            shutdown_tx,
            network_wake: network_wake.clone(),
            video_tracker: video_tracker.clone(),
        });

        let sup_handle = active_handle;
        let sup_wake = network_wake;
        let sup_conn_id = active_conn_id;
        let sup_vtracker = video_tracker;
        mobile_runtime().handle().spawn(async move {
            run_session_supervisor(
                config,
                core_host,
                observer,
                sup_handle,
                sup_conn_id,
                sup_vtracker,
                shutdown_rx,
                sup_wake,
            )
            .await;
        });

        Ok(session)
    }

    /// Permanently disconnects the session and cancels any pending auto-reconnect backoff.
    pub fn disconnect(&self) {
        let _ = self.shutdown_tx.send(true);
        self.network_wake.notify_waiters();
        if let Ok(mut guard) = self.active_handle.lock()
            && let Some(h) = guard.take()
        {
            h.close();
        }
    }

    /// Signals a mobile network transition (Wi-Fi ↔ 5G / Tailscale handoff): immediately wakes
    /// any pending reconnect backoff sleep (storing a permit if fired right before backoff starts),
    /// or requests a fresh video keyframe if connected.
    pub fn set_network_changed(&self) {
        self.network_wake.notify_one();
        if let Some(ActiveSessionHandle::Native(h)) = self.current_handle() {
            h.request_keyframe();
        }
    }

    // ------------------------------------------------------------------------
    // Pointer, Trackpad, Multi-Touch, Gamepad, Pen, Pinch & Keyboard Input
    // ------------------------------------------------------------------------

    pub fn send_mouse(&self, x: i32, y: i32, button_mask: u32) {
        match self.current_handle() {
            Some(ActiveSessionHandle::Native(h)) => h.send_mouse(x, y, button_mask),
            Some(ActiveSessionHandle::Rdp(h)) => h.send_mouse(x, y, button_mask),
            Some(ActiveSessionHandle::Vnc(h)) => h.send_mouse(x, y, button_mask),
            None => {}
        }
    }

    pub fn send_wheel(&self, x: i32, y: i32, button_mask: u32, delta_y: i16, delta_x: i16) {
        match self.current_handle() {
            Some(ActiveSessionHandle::Native(h)) => {
                h.send_wheel(x, y, button_mask, delta_y, delta_x)
            }
            Some(ActiveSessionHandle::Rdp(h)) => {
                h.send_monitor_mouse(0, x, y, button_mask, delta_y, delta_x)
            }
            Some(ActiveSessionHandle::Vnc(h)) => {
                // RFB encodes vertical scroll as button 4 (bit 3) / button 5 (bit 4).
                if delta_y != 0 {
                    let bit = if delta_y > 0 { 1u32 << 3 } else { 1u32 << 4 };
                    h.send_mouse(x, y, button_mask | bit);
                    h.send_mouse(x, y, button_mask);
                }
            }
            None => {}
        }
    }

    pub fn send_monitor_mouse(
        &self,
        monitor_index: u32,
        x: i32,
        y: i32,
        button_mask: u32,
        delta_y: i16,
        delta_x: i16,
    ) {
        match self.current_handle() {
            Some(ActiveSessionHandle::Native(h)) => {
                h.send_monitor_mouse(monitor_index, x, y, button_mask, delta_y, delta_x)
            }
            Some(ActiveSessionHandle::Rdp(h)) => {
                h.send_monitor_mouse(monitor_index, x, y, button_mask, delta_y, delta_x)
            }
            Some(ActiveSessionHandle::Vnc(h)) => h.send_mouse(x, y, button_mask),
            None => {}
        }
    }

    pub fn send_relative_mouse(
        &self,
        dx: i32,
        dy: i32,
        button_mask: u8,
        delta_y: i16,
        delta_x: i16,
    ) -> bool {
        match self.current_handle() {
            Some(ActiveSessionHandle::Native(h)) => {
                h.send_relative_mouse(dx, dy, button_mask, delta_y, delta_x)
            }
            _ => false,
        }
    }

    pub fn send_touch_event(
        &self,
        monitor_index: u32,
        contacts: Vec<MobileTouchContact>,
    ) -> Result<(), MobileError> {
        let h = self.require_native_handle()?;
        let payload = TouchEventPayload {
            monitor_index,
            contacts: contacts.into_iter().map(Into::into).collect(),
        };
        h.send_touch_event(payload)
            .map_err(MobileError::from_native_err)
    }

    pub fn send_gamepad_event(&self, report: MobileGamepadReport) -> Result<(), MobileError> {
        let h = self.require_native_handle()?;
        let payload: GamepadEventPayload = report.into();
        h.send_gamepad_event(payload)
            .map_err(MobileError::from_native_err)
    }

    pub fn send_pen_event(&self, event: MobilePenEvent) -> bool {
        match self.current_handle() {
            Some(ActiveSessionHandle::Native(h)) => h.send_pen_event(event.into()),
            _ => false,
        }
    }

    pub fn send_pinch_gesture(&self, gesture: MobilePinchGesture) -> bool {
        match self.current_handle() {
            Some(ActiveSessionHandle::Native(h)) => h.send_pinch_gesture(gesture.into()),
            _ => false,
        }
    }

    pub fn send_key(&self, keysym: u32, pressed: bool) {
        match self.current_handle() {
            Some(ActiveSessionHandle::Native(h)) => h.send_key(keysym, pressed),
            Some(ActiveSessionHandle::Rdp(h)) => h.send_key(keysym, pressed),
            Some(ActiveSessionHandle::Vnc(h)) => h.send_key(keysym, pressed),
            None => {}
        }
    }

    pub fn send_key_name(&self, key_name: String, pressed: bool) -> Result<(), MobileError> {
        let keysym = resolve_keysym(&key_name)
            .ok_or_else(|| MobileError::invalid(format!("Unknown key name: {key_name}")))?;
        self.send_key(keysym, pressed);
        Ok(())
    }

    pub fn send_text(&self, text: String) {
        let steps = text_to_key_events(&text, NewlineMode::Enter);
        for step in steps {
            self.send_key(step.keysym, step.pressed != 0);
        }
    }

    pub fn send_hotkey(&self, keys: Vec<String>) -> Result<(), MobileError> {
        if keys.is_empty() {
            return Err(MobileError::invalid("Hotkey key list cannot be empty."));
        }
        for k in &keys {
            if resolve_keysym(k).is_none() {
                return Err(MobileError::invalid(format!("Unknown hotkey token: {k}")));
            }
        }
        let steps = hotkey_to_key_events(&keys);
        for step in steps {
            self.send_key(step.keysym, step.pressed != 0);
        }
        Ok(())
    }

    // ------------------------------------------------------------------------
    // Clipboard, Monitors, Video, Audio, Curtain, Annotations & Support Chat
    // ------------------------------------------------------------------------

    pub fn send_clipboard_text(&self, text: String) {
        match self.current_handle() {
            Some(ActiveSessionHandle::Native(h)) => h.send_clipboard(&text),
            Some(ActiveSessionHandle::Rdp(h)) => h.send_clipboard(&text),
            Some(ActiveSessionHandle::Vnc(h)) => h.send_clipboard(&text),
            None => {}
        }
    }

    pub fn send_clipboard_image(&self, png_bytes: Vec<u8>) -> Result<(), MobileError> {
        let img = Arc::new(
            decode_raw_png_to_clipboard_image(&png_bytes).map_err(MobileError::invalid)?,
        );
        match self.current_handle() {
            Some(ActiveSessionHandle::Native(h)) => {
                h.send_clipboard_image(img);
                Ok(())
            }
            Some(ActiveSessionHandle::Rdp(h)) => {
                h.send_clipboard_image(img);
                Ok(())
            }
            Some(ActiveSessionHandle::Vnc(_)) => Err(MobileError::UnsupportedByHost {
                message: "Direct VNC does not support clipboard images.".into(),
            }),
            None => Err(MobileError::disconnected("Session is not connected.")),
        }
    }

    pub fn select_monitor(&self, monitor_index: u32) {
        match self.current_handle() {
            Some(ActiveSessionHandle::Native(h)) => h.select_monitor(monitor_index),
            Some(ActiveSessionHandle::Rdp(h)) => h.select_monitor(monitor_index),
            Some(ActiveSessionHandle::Vnc(_)) | None => {}
        }
    }

    pub fn subscribe_monitors(&self, monitors: Vec<u32>) {
        match self.current_handle() {
            Some(ActiveSessionHandle::Native(h)) => h.subscribe_monitors(monitors),
            Some(ActiveSessionHandle::Rdp(h)) => h.subscribe_monitors(monitors),
            Some(ActiveSessionHandle::Vnc(_)) | None => {}
        }
    }

    pub fn request_keyframe(&self) {
        if let Some(ActiveSessionHandle::Native(h)) = self.current_handle() {
            h.request_keyframe();
        }
    }

    pub fn request_resize(&self, width: u32, height: u32) {
        match self.current_handle() {
            Some(ActiveSessionHandle::Rdp(h)) => h.send_resize(width, height),
            Some(ActiveSessionHandle::Vnc(h)) => h.send_resize(width, height),
            Some(ActiveSessionHandle::Native(_)) | None => {}
        }
    }

    pub fn set_audio_enabled(&self, enabled: bool) {
        match self.current_handle() {
            Some(ActiveSessionHandle::Native(h)) => h.set_audio_enabled(enabled),
            Some(ActiveSessionHandle::Rdp(h)) => {
                let _ = h.set_audio_enabled(enabled);
            }
            Some(ActiveSessionHandle::Vnc(_)) | None => {}
        }
    }

    pub fn set_video_codec_config(
        &self,
        config: MobileVideoCodecConfig,
    ) -> Result<(), MobileError> {
        let h = self.require_native_handle()?;
        let payload: VideoCodecConfigPayload = config.clone().into();
        h.set_video_codec_config(payload)
            .map_err(MobileError::from_native_err)?;
        let mut tracker = self.video_tracker.lock().unwrap_or_else(|e| e.into_inner());
        tracker.config = config;
        tracker.consecutive_errors = 0;
        Ok(())
    }

    /// Resets the consecutive hardware video decode error counter after a healthy decoded frame.
    pub fn report_video_decode_ok(&self) {
        let mut tracker = self.video_tracker.lock().unwrap_or_else(|e| e.into_inner());
        tracker.consecutive_errors = 0;
    }

    /// Reports a hardware decoder failure (iOS VideoToolbox / Android MediaCodec) for automatic
    /// recovery: errors 1–4 request an immediate IDR keyframe; 5 consecutive errors automatically
    /// step down (`HEVC -> H.264 -> Lossless Tiles`) via `0x34 VideoCodecConfig`.
    pub fn report_video_decode_error(
        &self,
        _monitor_index: u32,
    ) -> Result<MobileVideoCodecMode, MobileError> {
        let h = self.require_native_handle()?;
        let (should_step_down, next_cfg) = {
            let mut tracker = self.video_tracker.lock().unwrap_or_else(|e| e.into_inner());
            tracker.consecutive_errors = tracker.consecutive_errors.saturating_add(1);
            if tracker.consecutive_errors < VIDEO_DECODE_STEPDOWN_THRESHOLD {
                (false, tracker.config.clone())
            } else {
                tracker.consecutive_errors = 0;
                let next_mode = match (tracker.active_codec, tracker.config.mode) {
                    (MobileActiveVideoCodec::Hevc, _) | (_, MobileVideoCodecMode::Hevc) => {
                        if tracker.h264_capable {
                            MobileVideoCodecMode::H264
                        } else {
                            MobileVideoCodecMode::Tiles
                        }
                    }
                    (MobileActiveVideoCodec::H264, _)
                    | (_, MobileVideoCodecMode::H264 | MobileVideoCodecMode::Auto) => {
                        MobileVideoCodecMode::Tiles
                    }
                    (MobileActiveVideoCodec::Tiles, MobileVideoCodecMode::Tiles) => {
                        MobileVideoCodecMode::Tiles
                    }
                };
                tracker.config.mode = next_mode;
                (true, tracker.config.clone())
            }
        };

        if should_step_down {
            let payload: VideoCodecConfigPayload = next_cfg.clone().into();
            h.set_video_codec_config(payload)
                .map_err(MobileError::from_native_err)?;
            h.request_keyframe();
        } else {
            h.request_keyframe();
        }
        Ok(next_cfg.mode)
    }

    pub fn set_privacy_curtain(
        &self,
        enabled: bool,
        lock_local_input: bool,
    ) -> Result<(), MobileError> {
        let h = self.require_native_handle()?;
        h.set_privacy_curtain(enabled, lock_local_input)
            .map_err(MobileError::from_native_err)
    }

    pub fn send_laser_move(
        &self,
        monitor_index: u32,
        x: i32,
        y: i32,
        color_rgb: u32,
    ) -> bool {
        match self.current_handle() {
            Some(ActiveSessionHandle::Native(h)) => {
                h.send_annotation_event(AnnotationEventPayload::LaserMove {
                    monitor_index,
                    x,
                    y,
                    color_rgb,
                })
            }
            _ => false,
        }
    }

    pub fn send_laser_off(&self) -> bool {
        match self.current_handle() {
            Some(ActiveSessionHandle::Native(h)) => {
                h.send_annotation_event(AnnotationEventPayload::LaserOff)
            }
            _ => false,
        }
    }

    pub fn send_annotation_clear(&self) -> bool {
        match self.current_handle() {
            Some(ActiveSessionHandle::Native(h)) => {
                h.send_annotation_event(AnnotationEventPayload::ClearAll)
            }
            _ => false,
        }
    }

    pub fn send_support_chat(
        &self,
        text: String,
        client_msg_id: Option<String>,
    ) -> Result<(), MobileError> {
        let h = self.require_native_handle()?;
        h.send_support_chat(SupportChatMessagePayload {
            text,
            client_msg_id,
            sender_name: None,
        })
        .map_err(MobileError::from_native_err)
    }

    pub fn send_file_small(&self, filename: String, data: Vec<u8>) -> Result<(), MobileError> {
        if filename.trim().is_empty() {
            return Err(MobileError::invalid("Filename cannot be empty."));
        }
        if data.len() > MAX_NATIVE_FILE_BYTES {
            return Err(MobileError::invalid(format!(
                "Small file transfer exceeds {} MiB limit.",
                MAX_NATIVE_FILE_BYTES / (1024 * 1024)
            )));
        }
        let h = self.require_native_handle()?;
        h.send_file(filename, data);
        Ok(())
    }

    // ------------------------------------------------------------------------
    // Remote ConPTY Shell
    // ------------------------------------------------------------------------

    pub fn shell_open(
        &self,
        shell_id: u32,
        kind: MobileRemoteShellKind,
        cols: u16,
        rows: u16,
        initial_cwd: Option<String>,
    ) -> Result<(), MobileError> {
        let h = self.require_native_handle()?;
        h.send_shell_control(ShellControlPayload::Open {
            shell_id,
            kind: kind.into(),
            cols,
            rows,
            initial_cwd,
        })
        .map_err(MobileError::from_native_err)
    }

    pub fn shell_resize(&self, shell_id: u32, cols: u16, rows: u16) -> Result<(), MobileError> {
        let h = self.require_native_handle()?;
        h.send_shell_control(ShellControlPayload::Resize {
            shell_id,
            cols,
            rows,
        })
        .map_err(MobileError::from_native_err)
    }

    pub fn shell_close(&self, shell_id: u32) -> Result<(), MobileError> {
        let h = self.require_native_handle()?;
        h.send_shell_control(ShellControlPayload::Close { shell_id })
            .map_err(MobileError::from_native_err)
    }

    pub fn shell_send_input(&self, shell_id: u32, data: Vec<u8>) -> Result<(), MobileError> {
        let h = self.require_native_handle()?;
        h.send_shell_input(shell_id, data)
            .map_err(MobileError::from_native_err)
    }

    // ------------------------------------------------------------------------
    // Async Request-Response Controls (Power, Display Resize, Files)
    // ------------------------------------------------------------------------

    pub async fn request_power_action(
        &self,
        action: MobilePowerAction,
    ) -> Result<MobilePowerActionResult, MobileError> {
        let h = self.require_native_handle()?;
        let res = h
            .request_power_action(action.into(), POWER_RPC_TIMEOUT)
            .await
            .map_err(MobileError::from_native_err)?;
        Ok(res.into())
    }

    pub async fn request_display_modes(
        &self,
        monitor_index: u32,
    ) -> Result<MobileDisplayModeResponse, MobileError> {
        let h = self.require_native_handle()?;
        let (_, res) = h
            .request_display_mode(DisplayModeOp::QueryModes { monitor_index }, CONTROL_RPC_TIMEOUT)
            .await
            .map_err(MobileError::from_native_err)?;
        Ok(res.into())
    }

    pub async fn apply_display_mode(
        &self,
        monitor_index: u32,
        width: u32,
        height: u32,
        refresh_hz: Option<u32>,
        dpi_scale_pct: Option<u32>,
        auto_restore_on_disconnect: bool,
    ) -> Result<MobileDisplayModeResponse, MobileError> {
        let h = self.require_native_handle()?;
        let (_, res) = h
            .request_display_mode(
                DisplayModeOp::ApplyMode {
                    monitor_index,
                    width,
                    height,
                    refresh_hz,
                    dpi_scale_pct,
                    auto_restore_on_disconnect,
                },
                CONTROL_RPC_TIMEOUT,
            )
            .await
            .map_err(MobileError::from_native_err)?;
        Ok(res.into())
    }

    pub async fn confirm_display_mode(
        &self,
        monitor_index: u32,
    ) -> Result<MobileDisplayModeResponse, MobileError> {
        let h = self.require_native_handle()?;
        let (_, res) = h
            .request_display_mode(
                DisplayModeOp::ConfirmMode { monitor_index },
                CONTROL_RPC_TIMEOUT,
            )
            .await
            .map_err(MobileError::from_native_err)?;
        Ok(res.into())
    }

    pub async fn restore_display_mode(
        &self,
        monitor_index: u32,
    ) -> Result<MobileDisplayModeResponse, MobileError> {
        let h = self.require_native_handle()?;
        let (_, res) = h
            .request_display_mode(
                DisplayModeOp::RestoreOriginal { monitor_index },
                CONTROL_RPC_TIMEOUT,
            )
            .await
            .map_err(MobileError::from_native_err)?;
        Ok(res.into())
    }

    pub async fn list_remote_files(&self) -> Result<Vec<MobileRemoteFileEntry>, MobileError> {
        let h = self.require_native_handle()?;
        let resp = h
            .list_remote_files(CONTROL_RPC_TIMEOUT)
            .await
            .map_err(MobileError::from_native_err)?;
        if !resp.ok {
            return Err(MobileError::PermissionDenied {
                message: resp
                    .error
                    .unwrap_or_else(|| "Remote host refused file list request.".into()),
            });
        }
        Ok(resp.files.into_iter().map(Into::into).collect())
    }

    pub async fn browse_remote_roots(&self) -> Result<MobileFileBrowserResponse, MobileError> {
        let h = self.require_native_handle()?;
        let resp = h
            .request_file_browser(FileBrowserOp::ListRoots, CONTROL_RPC_TIMEOUT)
            .await
            .map_err(MobileError::from_native_err)?;
        Ok(resp.into())
    }

    pub async fn browse_remote_dir(
        &self,
        path: String,
    ) -> Result<MobileFileBrowserResponse, MobileError> {
        let h = self.require_native_handle()?;
        let resp = h
            .request_file_browser(FileBrowserOp::ListDir { path }, CONTROL_RPC_TIMEOUT)
            .await
            .map_err(MobileError::from_native_err)?;
        Ok(resp.into())
    }
}

// ============================================================================
// Background Connection & Auto-Reconnect Supervisor
// ============================================================================

#[allow(clippy::too_many_arguments)]
async fn run_session_supervisor(
    config: MobileHostConfig,
    core_host: HostConfig,
    observer: Arc<dyn MobileSessionObserver>,
    active_handle: Arc<Mutex<Option<ActiveSessionHandle>>>,
    active_conn_id: Arc<AtomicU64>,
    video_tracker: Arc<Mutex<VideoDecodeTracker>>,
    mut shutdown_rx: watch::Receiver<bool>,
    network_wake: Arc<Notify>,
) {
    let mut attempt: u32 = 0;
    loop {
        if *shutdown_rx.borrow() {
            observer.on_state_changed(MobileSessionState::Disconnected {
                reason: None,
                recoverable: false,
            });
            return;
        }

        observer.on_state_changed(MobileSessionState::Connecting);
        let conn_id = active_conn_id.fetch_add(1, Ordering::AcqRel) + 1;
        {
            let mut tracker = video_tracker.lock().unwrap_or_else(|e| e.into_inner());
            tracker.consecutive_errors = 0;
        }

        let outcome = match config.protocol {
            MobileProtocol::Native => {
                run_native_attempt(
                    &config,
                    core_host.clone(),
                    conn_id,
                    &active_conn_id,
                    &active_handle,
                    &video_tracker,
                    &observer,
                    &mut shutdown_rx,
                )
                .await
            }
            MobileProtocol::Rdp => {
                run_rdp_attempt(
                    &config,
                    core_host.clone(),
                    conn_id,
                    &active_conn_id,
                    &active_handle,
                    &observer,
                    &mut shutdown_rx,
                )
                .await
            }
            MobileProtocol::Vnc => {
                run_vnc_attempt(
                    core_host.clone(),
                    &active_handle,
                    &observer,
                    &mut shutdown_rx,
                )
                .await
            }
        };

        if let Ok(mut guard) = active_handle.lock()
            && let Some(h) = guard.take()
        {
            h.close();
        }

        if *shutdown_rx.borrow() {
            observer.on_state_changed(MobileSessionState::Disconnected {
                reason: None,
                recoverable: false,
            });
            return;
        }

        if outcome.reached_ready {
            attempt = 0;
        }

        let err_str = outcome
            .last_error
            .unwrap_or_else(|| "Remote desktop connection closed.".to_string());
        let recoverable = !is_non_recoverable_disconnect_error(&err_str);

        if !config.auto_reconnect || !recoverable || attempt >= AUTO_RECONNECT_MAX_ATTEMPTS {
            observer.on_state_changed(MobileSessionState::Disconnected {
                reason: Some(err_str),
                recoverable,
            });
            return;
        }

        attempt = attempt.saturating_add(1);
        let jitter = rand::random::<f64>();
        let delay_ms = compute_reconnect_backoff_ms(attempt, jitter);
        observer.on_state_changed(MobileSessionState::Reconnecting {
            attempt,
            max_attempts: AUTO_RECONNECT_MAX_ATTEMPTS,
            delay_ms,
            reason: err_str,
        });

        tokio::select! {
            biased;
            changed = shutdown_rx.changed() => {
                if changed.is_err() || *shutdown_rx.borrow() {
                    observer.on_state_changed(MobileSessionState::Disconnected {
                        reason: None,
                        recoverable: false,
                    });
                    return;
                }
            }
            _ = network_wake.notified() => {}
            _ = tokio::time::sleep(Duration::from_millis(delay_ms)) => {}
        }
    }
}

async fn recv_opt<T>(rx: &mut Option<mpsc::Receiver<T>>) -> Option<T> {
    match rx {
        Some(r) => r.recv().await,
        None => std::future::pending().await,
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_native_attempt(
    config: &MobileHostConfig,
    core_host: HostConfig,
    conn_id: u64,
    active_conn_id: &Arc<AtomicU64>,
    active_handle: &Arc<Mutex<Option<ActiveSessionHandle>>>,
    video_tracker: &Arc<Mutex<VideoDecodeTracker>>,
    observer: &Arc<dyn MobileSessionObserver>,
    shutdown_rx: &mut watch::Receiver<bool>,
) -> AttemptOutcome {
    let (audio_tx, audio_rx) = mpsc::channel::<SessionAudioPacket>(32);
    let audio_slot = AudioSinkSlot::new().scoped(active_conn_id.clone(), conn_id);
    audio_slot.attach(audio_tx);
    let mut audio_rx = Some(audio_rx);

    let (cursor_tx, mut cursor_rx) = watch::channel(None);
    let cursor_slot = CursorSinkSlot::new(cursor_tx).scoped(active_conn_id.clone(), conn_id);
    let mut cursor_open = true;

    let (shell_tx, mut shell_rx) = broadcast::channel::<RemoteShellUpdate>(128);
    let shell_slot = ShellSinkSlot::new(shell_tx).scoped(active_conn_id.clone(), conn_id);
    let mut shell_open = true;

    let mut raw_video_rx: Option<mpsc::Receiver<RawVideoFrame>> = None;
    let mut tile_overlay_rx = None;
    let external_video = if config.hardware_video_h264 || config.hardware_video_hevc {
        let (rv_tx, rv_rx) = mpsc::channel(8);
        let (to_tx, to_rx) = mpsc::channel(8);
        raw_video_rx = Some(rv_rx);
        tile_overlay_rx = Some(to_rx);
        Some(ExternalVideoConfig {
            h264_capable: config.hardware_video_h264,
            hevc_capable: config.hardware_video_hevc,
            multi_monitor_video_capable: config.multi_monitor_video,
            raw_video_sink: RawVideoSinkSlot::with_sender(rv_tx)
                .scoped(active_conn_id.clone(), conn_id),
            tile_overlay_sink: Some(
                TileOverlaySinkSlot::with_sender(to_tx).scoped(active_conn_id.clone(), conn_id),
            ),
        })
    } else {
        None
    };

    let mut gamepad_status_rx = None;
    let gamepad_status_sink = if config.enable_gamepad {
        let (gs_tx, gs_rx) = mpsc::channel(32);
        gamepad_status_rx = Some(gs_rx);
        Some(GamepadStatusSinkSlot::with_sender(gs_tx).scoped(active_conn_id.clone(), conn_id))
    } else {
        None
    };

    let initial_video_config = {
        let tracker = video_tracker.lock().unwrap_or_else(|e| e.into_inner());
        Some(VideoCodecConfigPayload::from(tracker.config.clone()))
    };

    let options = NativeClientOptions {
        client_name: config.client_name.clone(),
        external_video,
        gamepad_status_sink,
        touch_input_capable: config.enable_touch_input,
        gamepad_capable: config.enable_gamepad,
        mobile_abr_capable: config.enable_mobile_abr,
        initial_video_config,
    };

    let (handle, mut ev_rx) = connect_direct_native_with_options(
        core_host,
        config.enable_audio,
        Some(audio_slot),
        Some(cursor_slot),
        None,
        Some(shell_slot),
        options,
    );

    {
        let mut guard = active_handle.lock().unwrap_or_else(|e| e.into_inner());
        *guard = Some(ActiveSessionHandle::Native(Box::new(handle.clone())));
    }

    let mut reached_ready = false;
    let mut last_error: Option<String> = None;

    loop {
        tokio::select! {
            biased;
            changed = shutdown_rx.changed() => {
                if changed.is_err() || *shutdown_rx.borrow() {
                    handle.close();
                    break;
                }
            }
            ev = ev_rx.recv() => {
                let Some(ev) = ev else { break; };
                match ev {
                    DirectNativeEvent::ApprovalPending { timeout_secs } => {
                        observer.on_state_changed(MobileSessionState::ApprovalPending { timeout_secs });
                    }
                    DirectNativeEvent::Ready {
                        width,
                        height,
                        name,
                        host_version,
                        monitors,
                        active_monitor,
                        audio_supported,
                        audio_allowed,
                        clipboard_image_supported,
                        cursor_shape_supported,
                        multi_monitor_supported,
                        file_transfer_v2_supported,
                        max_chunked_file_bytes,
                        power_actions_supported,
                        power_actions_allowed,
                        host_mac_address,
                        display_resize_supported,
                        display_resize_allowed,
                        privacy_curtain_supported,
                        privacy_curtain_allowed,
                        privacy_curtain_active,
                        privacy_curtain_local_input_locked,
                        video_h264_supported,
                        video_hevc_supported,
                        video_encoder_name,
                        token_label,
                        token_role,
                        token_expires_at,
                        input_allowed,
                        clipboard_allowed,
                        files_allowed,
                        relative_mouse_supported,
                        pen_input_supported,
                        precision_gesture_supported,
                        annotations_supported,
                        annotations_allowed,
                        support_chat_supported,
                        support_chat_allowed,
                        remote_shell_supported,
                        remote_shell_allowed,
                        file_browser_supported,
                        file_browser_allowed,
                        touch_input_supported,
                        gamepad_supported,
                        gamepad_allowed,
                        gamepad_driver_available,
                        mobile_abr_supported,
                        active_transport,
                        ..
                    } => {
                        reached_ready = true;
                        observer.on_state_changed(MobileSessionState::Connected);
                        observer.on_ready(MobileSessionCapabilities {
                            protocol: MobileProtocol::Native,
                            width,
                            height,
                            host_name: name,
                            host_version,
                            monitors: monitors.into_iter().map(Into::into).collect(),
                            active_monitor,
                            active_transport: active_transport.into(),
                            token_role: token_role.map(Into::into),
                            token_label,
                            token_expires_at,
                            input_allowed,
                            clipboard_allowed,
                            files_allowed,
                            audio_supported,
                            audio_allowed,
                            clipboard_image_supported,
                            cursor_shape_supported,
                            multi_monitor_supported,
                            file_transfer_v2_supported,
                            max_chunked_file_bytes,
                            power_actions_supported,
                            power_actions_allowed,
                            host_mac_address,
                            display_resize_supported,
                            display_resize_allowed,
                            privacy_curtain_supported,
                            privacy_curtain_allowed,
                            privacy_curtain_active,
                            privacy_curtain_local_input_locked,
                            video_h264_supported,
                            video_hevc_supported,
                            video_encoder_name,
                            relative_mouse_supported,
                            pen_input_supported,
                            precision_gesture_supported,
                            annotations_supported,
                            annotations_allowed,
                            support_chat_supported,
                            support_chat_allowed,
                            remote_shell_supported,
                            remote_shell_allowed,
                            file_browser_supported,
                            file_browser_allowed,
                            touch_input_supported,
                            gamepad_supported,
                            gamepad_allowed,
                            gamepad_driver_available,
                            mobile_abr_supported,
                        });
                    }
                    DirectNativeEvent::Frame(frame) => {
                        observer.on_rgba_frame(MobileRgbaFrame {
                            monitor_index: 0,
                            width: frame.width,
                            height: frame.height,
                            seq: frame.seq,
                            rgba: frame.data.to_vec(),
                        });
                    }
                    DirectNativeEvent::MonitorFrame { monitor_index, frame } => {
                        observer.on_rgba_frame(MobileRgbaFrame {
                            monitor_index,
                            width: frame.width,
                            height: frame.height,
                            seq: frame.seq,
                            rgba: frame.data.to_vec(),
                        });
                    }
                    DirectNativeEvent::MonitorsChanged { monitors, active_monitor, width, height } => {
                        observer.on_monitors_changed(
                            monitors.into_iter().map(Into::into).collect(),
                            active_monitor,
                            width,
                            height,
                        );
                    }
                    DirectNativeEvent::Clipboard(text) => observer.on_clipboard_text(text),
                    DirectNativeEvent::ClipboardImage(img) => {
                        observer.on_clipboard_image(img.png_bytes, img.width, img.height);
                    }
                    DirectNativeEvent::Telemetry(t) => observer.on_telemetry(t.into()),
                    DirectNativeEvent::AudioStatus { allowed, active, message } => {
                        observer.on_audio_status(MobileAudioStatus {
                            supported: true,
                            allowed,
                            active,
                            message,
                        });
                    }
                    DirectNativeEvent::VideoCodecStatus(status) => {
                        let mapped: MobileVideoCodecStatus = status.into();
                        {
                            let mut tracker = video_tracker.lock().unwrap_or_else(|e| e.into_inner());
                            tracker.active_codec = mapped.active_codec;
                        }
                        observer.on_video_codec_status(mapped);
                    }
                    DirectNativeEvent::GamepadStatus(status) => {
                        observer.on_gamepad_status(status.into());
                    }
                    DirectNativeEvent::PrivacyCurtainStatus(status) => {
                        observer.on_privacy_curtain_status(status.into());
                    }
                    DirectNativeEvent::AnnotationStatus(status) => {
                        observer.on_annotation_status(status.into());
                    }
                    DirectNativeEvent::SupportChatEvent(msg) => {
                        observer.on_support_chat(msg.into());
                    }
                    DirectNativeEvent::FileTransferAck { filename, ok, saved_path, error } => {
                        observer.on_file_transfer_ack(MobileFileTransferAck {
                            filename,
                            ok,
                            saved_path,
                            error,
                        });
                    }
                    DirectNativeEvent::DisplayModeUpdate { response, .. } => {
                        observer.on_display_mode_update(response.into());
                    }
                    DirectNativeEvent::RemoteShellPolicy { allowed, message } => {
                        observer.on_shell_event(MobileShellEvent::PolicyChanged { allowed, message });
                    }
                    DirectNativeEvent::Error(err) => {
                        last_error = Some(err.clone());
                        observer.on_error(err);
                    }
                    DirectNativeEvent::Closed => break,
                    DirectNativeEvent::HostUpdateStatus(_)
                    | DirectNativeEvent::FileBrowserPolicy(_)
                    | DirectNativeEvent::PowerActionsPolicy(_)
                    | DirectNativeEvent::DecoderDiag(_) => {}
                }
            }
            rv = recv_opt(&mut raw_video_rx), if raw_video_rx.is_some() => {
                match rv {
                    Some(frame) => {
                        observer.on_video_frame(MobileVideoFrame {
                            monitor_index: frame.monitor_index,
                            codec: frame.codec.into(),
                            width: frame.width,
                            height: frame.height,
                            seq: frame.seq,
                            is_keyframe: frame.is_keyframe,
                            bitrate_kbps: frame.bitrate_kbps,
                            annex_b: frame.annex_b,
                        });
                    }
                    None => raw_video_rx = None,
                }
            }
            ov = recv_opt(&mut tile_overlay_rx), if tile_overlay_rx.is_some() => {
                match ov {
                    Some(overlay) => {
                        observer.on_tile_overlay(MobileTileOverlay {
                            monitor_index: overlay.monitor_index,
                            frame_width: overlay.frame_width,
                            frame_height: overlay.frame_height,
                            seq: overlay.seq,
                            is_full_frame: overlay.is_full_frame,
                            moves: overlay
                                .moves
                                .into_iter()
                                .map(|m| MobileMoveRect {
                                    src_x: m.src_x,
                                    src_y: m.src_y,
                                    dst_x: m.dst_x,
                                    dst_y: m.dst_y,
                                    width: m.w,
                                    height: m.h,
                                })
                                .collect(),
                            tiles: overlay
                                .tiles
                                .into_iter()
                                .map(|t| MobileTilePatch {
                                    x: t.x,
                                    y: t.y,
                                    width: t.width,
                                    height: t.height,
                                    rgba: t.rgba,
                                })
                                .collect(),
                        });
                    }
                    None => tile_overlay_rx = None,
                }
            }
            pkt = recv_opt(&mut audio_rx), if audio_rx.is_some() => {
                match pkt {
                    Some(SessionAudioPacket::Opus(frame)) => {
                        observer.on_audio_packet(MobileAudioPacket::Opus {
                            seq: frame.seq,
                            payload: frame.payload,
                        });
                    }
                    Some(SessionAudioPacket::PcmStereo48k { seq, samples }) => {
                        observer.on_audio_packet(MobileAudioPacket::PcmStereo48k {
                            seq,
                            samples: samples.to_vec(),
                        });
                    }
                    Some(SessionAudioPacket::FlushBarrier(_)) => {}
                    None => audio_rx = None,
                }
            }
            gs = recv_opt(&mut gamepad_status_rx), if gamepad_status_rx.is_some() => {
                match gs {
                    Some(status) => {
                        // Non-Rumble statuses (`Policy`, `SlotState`, `Error`) are already delivered
                        // reliably via `DirectNativeEvent::GamepadStatus`; only `Rumble` routes
                        // exclusively through `gamepad_status_sink` to avoid duplicate callbacks.
                        if status.kind == GamepadStatusKind::Rumble {
                            observer.on_gamepad_status(status.into());
                        }
                    }
                    None => gamepad_status_rx = None,
                }
            }
            res = cursor_rx.changed(), if cursor_open => {
                if res.is_err() {
                    cursor_open = false;
                } else {
                    let shape = cursor_rx.borrow_and_update().clone();
                    if let Some(shape) = shape {
                        observer.on_cursor_shape(MobileCursorShape::from(shape.as_ref()));
                    }
                }
            }
            res = shell_rx.recv(), if shell_open => {
                match res {
                    Ok(update) => {
                        let mapped = match update {
                            RemoteShellUpdate::Opened { shell_id, shell_kind, shell_label, cwd } => {
                                MobileShellEvent::Opened {
                                    shell_id,
                                    shell_kind: shell_kind.into(),
                                    shell_label,
                                    cwd,
                                }
                            }
                            RemoteShellUpdate::Output { shell_id, data } => {
                                MobileShellEvent::Output { shell_id, data }
                            }
                            RemoteShellUpdate::Exited { shell_id, exit_code, reason } => {
                                MobileShellEvent::Exited { shell_id, exit_code, reason }
                            }
                            RemoteShellUpdate::PolicyChanged { allowed, message } => {
                                MobileShellEvent::PolicyChanged { allowed, message }
                            }
                            RemoteShellUpdate::Error { shell_id, message } => {
                                MobileShellEvent::Error { shell_id, message }
                            }
                            RemoteShellUpdate::SessionDisconnected { reason } => {
                                MobileShellEvent::SessionDisconnected { reason }
                            }
                        };
                        observer.on_shell_event(mapped);
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => {}
                    Err(broadcast::error::RecvError::Closed) => shell_open = false,
                }
            }
        }
    }

    handle.close();
    AttemptOutcome {
        reached_ready,
        last_error,
    }
}

async fn run_rdp_attempt(
    config: &MobileHostConfig,
    core_host: HostConfig,
    conn_id: u64,
    active_conn_id: &Arc<AtomicU64>,
    active_handle: &Arc<Mutex<Option<ActiveSessionHandle>>>,
    observer: &Arc<dyn MobileSessionObserver>,
    shutdown_rx: &mut watch::Receiver<bool>,
) -> AttemptOutcome {
    let (audio_tx, audio_rx) = mpsc::channel::<SessionAudioPacket>(32);
    let audio_slot = AudioSinkSlot::new().scoped(active_conn_id.clone(), conn_id);
    audio_slot.attach(audio_tx);
    let mut audio_rx = Some(audio_rx);

    let (handle, mut ev_rx) =
        connect_direct_rdp_with_audio(core_host, config.enable_audio, Some(audio_slot));
    {
        let mut guard = active_handle.lock().unwrap_or_else(|e| e.into_inner());
        *guard = Some(ActiveSessionHandle::Rdp(handle.clone()));
    }

    let mut reached_ready = false;
    let mut last_error: Option<String> = None;

    loop {
        tokio::select! {
            biased;
            changed = shutdown_rx.changed() => {
                if changed.is_err() || *shutdown_rx.borrow() {
                    handle.close();
                    break;
                }
            }
            ev = ev_rx.recv() => {
                let Some(ev) = ev else { break; };
                match ev {
                    DirectRdpEvent::Ready {
                        width,
                        height,
                        name,
                        monitors,
                        active_monitor,
                        multi_monitor_supported,
                        audio_supported,
                        audio_allowed,
                        clipboard_image_supported,
                        active_transport,
                        ..
                    } => {
                        reached_ready = true;
                        observer.on_state_changed(MobileSessionState::Connected);
                        observer.on_ready(MobileSessionCapabilities {
                            protocol: MobileProtocol::Rdp,
                            width,
                            height,
                            host_name: name,
                            host_version: None,
                            monitors: monitors.into_iter().map(Into::into).collect(),
                            active_monitor,
                            active_transport: active_transport.into(),
                            token_role: None,
                            token_label: None,
                            token_expires_at: None,
                            input_allowed: true,
                            clipboard_allowed: true,
                            files_allowed: false,
                            audio_supported,
                            audio_allowed,
                            clipboard_image_supported,
                            cursor_shape_supported: false,
                            multi_monitor_supported,
                            file_transfer_v2_supported: false,
                            max_chunked_file_bytes: 0,
                            power_actions_supported: false,
                            power_actions_allowed: false,
                            host_mac_address: None,
                            display_resize_supported: true,
                            display_resize_allowed: true,
                            privacy_curtain_supported: false,
                            privacy_curtain_allowed: false,
                            privacy_curtain_active: false,
                            privacy_curtain_local_input_locked: false,
                            video_h264_supported: false,
                            video_hevc_supported: false,
                            video_encoder_name: None,
                            relative_mouse_supported: false,
                            pen_input_supported: false,
                            precision_gesture_supported: false,
                            annotations_supported: false,
                            annotations_allowed: false,
                            support_chat_supported: false,
                            support_chat_allowed: false,
                            remote_shell_supported: false,
                            remote_shell_allowed: false,
                            file_browser_supported: false,
                            file_browser_allowed: false,
                            touch_input_supported: false,
                            gamepad_supported: false,
                            gamepad_allowed: false,
                            gamepad_driver_available: false,
                            mobile_abr_supported: false,
                        });
                    }
                    DirectRdpEvent::Frame(frame) => {
                        observer.on_rgba_frame(MobileRgbaFrame {
                            monitor_index: 0,
                            width: frame.width,
                            height: frame.height,
                            seq: frame.seq,
                            rgba: frame.data.to_vec(),
                        });
                    }
                    DirectRdpEvent::MonitorFrame { monitor_index, frame } => {
                        observer.on_rgba_frame(MobileRgbaFrame {
                            monitor_index,
                            width: frame.width,
                            height: frame.height,
                            seq: frame.seq,
                            rgba: frame.data.to_vec(),
                        });
                    }
                    DirectRdpEvent::MonitorsChanged { monitors, active_monitor, width, height } => {
                        observer.on_monitors_changed(
                            monitors.into_iter().map(Into::into).collect(),
                            active_monitor,
                            width,
                            height,
                        );
                    }
                    DirectRdpEvent::Resize { width, height } => {
                        observer.on_monitors_changed(Vec::new(), 0, width, height);
                    }
                    DirectRdpEvent::Clipboard(text) => observer.on_clipboard_text(text),
                    DirectRdpEvent::ClipboardImage(img) => {
                        observer.on_clipboard_image(img.png_bytes, img.width, img.height);
                    }
                    DirectRdpEvent::AudioStatus { supported, allowed, active, message } => {
                        observer.on_audio_status(MobileAudioStatus {
                            supported,
                            allowed,
                            active,
                            message,
                        });
                    }
                    DirectRdpEvent::Error(err) => {
                        last_error = Some(err.clone());
                        observer.on_error(err);
                    }
                    DirectRdpEvent::Closed => break,
                    DirectRdpEvent::DriveActivity(_) => {}
                }
            }
            pkt = recv_opt(&mut audio_rx), if audio_rx.is_some() => {
                match pkt {
                    Some(SessionAudioPacket::PcmStereo48k { seq, samples }) => {
                        observer.on_audio_packet(MobileAudioPacket::PcmStereo48k {
                            seq,
                            samples: samples.to_vec(),
                        });
                    }
                    Some(SessionAudioPacket::Opus(frame)) => {
                        observer.on_audio_packet(MobileAudioPacket::Opus {
                            seq: frame.seq,
                            payload: frame.payload,
                        });
                    }
                    Some(SessionAudioPacket::FlushBarrier(_)) => {}
                    None => audio_rx = None,
                }
            }
        }
    }

    handle.close();
    AttemptOutcome {
        reached_ready,
        last_error,
    }
}

async fn run_vnc_attempt(
    core_host: HostConfig,
    active_handle: &Arc<Mutex<Option<ActiveSessionHandle>>>,
    observer: &Arc<dyn MobileSessionObserver>,
    shutdown_rx: &mut watch::Receiver<bool>,
) -> AttemptOutcome {
    let via_ssh = core_host.ssh_tunnel.as_ref().is_some_and(|s| s.enabled);
    let (handle, mut ev_rx) = connect_direct_vnc(core_host);
    {
        let mut guard = active_handle.lock().unwrap_or_else(|e| e.into_inner());
        *guard = Some(ActiveSessionHandle::Vnc(handle.clone()));
    }

    let mut reached_ready = false;
    let mut last_error: Option<String> = None;

    loop {
        tokio::select! {
            biased;
            changed = shutdown_rx.changed() => {
                if changed.is_err() || *shutdown_rx.borrow() {
                    handle.close();
                    break;
                }
            }
            ev = ev_rx.recv() => {
                let Some(ev) = ev else { break; };
                match ev {
                    DirectVncEvent::Ready { width, height, name } => {
                        reached_ready = true;
                        observer.on_state_changed(MobileSessionState::Connected);
                        observer.on_ready(MobileSessionCapabilities {
                            protocol: MobileProtocol::Vnc,
                            width,
                            height,
                            host_name: name,
                            host_version: None,
                            monitors: vec![MobileMonitorInfo {
                                index: 0,
                                name: "Primary".into(),
                                x: 0,
                                y: 0,
                                width,
                                height,
                                is_primary: true,
                                is_hdr: false,
                            }],
                            active_monitor: 0,
                            active_transport: if via_ssh {
                                MobileActiveTransport::SshTcp
                            } else {
                                MobileActiveTransport::Tcp
                            },
                            token_role: None,
                            token_label: None,
                            token_expires_at: None,
                            input_allowed: true,
                            clipboard_allowed: true,
                            files_allowed: false,
                            audio_supported: false,
                            audio_allowed: false,
                            clipboard_image_supported: false,
                            cursor_shape_supported: false,
                            multi_monitor_supported: false,
                            file_transfer_v2_supported: false,
                            max_chunked_file_bytes: 0,
                            power_actions_supported: false,
                            power_actions_allowed: false,
                            host_mac_address: None,
                            display_resize_supported: true,
                            display_resize_allowed: true,
                            privacy_curtain_supported: false,
                            privacy_curtain_allowed: false,
                            privacy_curtain_active: false,
                            privacy_curtain_local_input_locked: false,
                            video_h264_supported: false,
                            video_hevc_supported: false,
                            video_encoder_name: None,
                            relative_mouse_supported: false,
                            pen_input_supported: false,
                            precision_gesture_supported: false,
                            annotations_supported: false,
                            annotations_allowed: false,
                            support_chat_supported: false,
                            support_chat_allowed: false,
                            remote_shell_supported: false,
                            remote_shell_allowed: false,
                            file_browser_supported: false,
                            file_browser_allowed: false,
                            touch_input_supported: false,
                            gamepad_supported: false,
                            gamepad_allowed: false,
                            gamepad_driver_available: false,
                            mobile_abr_supported: false,
                        });
                    }
                    DirectVncEvent::Frame(frame) => {
                        observer.on_rgba_frame(MobileRgbaFrame {
                            monitor_index: 0,
                            width: frame.width,
                            height: frame.height,
                            seq: frame.seq,
                            rgba: frame.data.to_vec(),
                        });
                    }
                    DirectVncEvent::Resize { width, height } => {
                        observer.on_monitors_changed(Vec::new(), 0, width, height);
                    }
                    DirectVncEvent::Clipboard(text) => observer.on_clipboard_text(text),
                    DirectVncEvent::Error(err) => {
                        last_error = Some(err.clone());
                        observer.on_error(err);
                    }
                    DirectVncEvent::Closed => break,
                }
            }
        }
    }

    handle.close();
    AttemptOutcome {
        reached_ready,
        last_error,
    }
}
