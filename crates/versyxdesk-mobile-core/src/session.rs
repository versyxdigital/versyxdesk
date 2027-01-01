use crate::error::MobileError;
use crate::mobile_runtime;
use crate::types::{
    MobileActiveTransport, MobileActiveVideoCodec, MobileAnnotationPoint, MobileAnnotationStatus,
    MobileAudioPacket, MobileAudioStatus, MobileChunkedTransferResult, MobileCursorShape,
    MobileDisplayModeResponse, MobileFileBrowserResponse, MobileFileTransferAck,
    MobileGamepadReport, MobileGamepadStatus, MobileHostConfig, MobileMonitorInfo, MobileMoveRect,
    MobilePenEvent, MobilePinchGesture, MobilePowerAction, MobilePowerActionResult,
    MobilePrivacyCurtainStatus, MobileProtocol, MobileRemoteFileEntry, MobileRemoteShellKind,
    MobileRgbaFrame, MobileSessionCapabilities, MobileSessionState, MobileShellEvent,
    MobileSupportChatMessage, MobileTelemetry, MobileTileOverlay, MobileTilePatch,
    MobileTouchContact, MobileVideoCodecConfig, MobileVideoCodecMode, MobileVideoCodecStatus,
    MobileVideoFrame,
};
use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::OsString;
use std::io::{Read as _, Seek as _, SeekFrom, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, mpsc, watch};
use versyxdesk_core::desktop::audio::SessionAudioPacket;
use versyxdesk_core::desktop::clipboard_image::decode_raw_png_to_clipboard_image;
use versyxdesk_core::desktop::direct_native::{
    AudioSinkSlot, CursorSinkSlot, DecodedTileOverlay, DirectNativeEvent, DirectNativeHandle,
    ExternalMediaFrame, ExternalMediaSinkSlot, ExternalVideoConfig, FileTransferWireMessage,
    GamepadStatusSinkSlot, NativeClientOptions, RawVideoFrame, RawVideoSinkSlot, RemoteShellUpdate,
    ShellSinkSlot, connect_direct_native_with_options,
};
use versyxdesk_core::desktop::direct_rdp::{
    DirectRdpEvent, DirectRdpHandle, connect_direct_rdp_with_audio,
};
use versyxdesk_core::desktop::direct_vnc::{DirectVncEvent, DirectVncHandle, connect_direct_vnc};
use versyxdesk_core::desktop::keysyms::{
    hotkey_to_key_events, resolve_keysym, text_to_key_events,
};
use versyxdesk_core::desktop::native_proto::{
    AnnotationEventPayload, DisplayModeOp, FILE_CHUNK_SIZE, FileBrowserOp, FileChunkPayload,
    FileTransferBeginPayload, FileTransferDirection, FileTransferPhase, GamepadEventPayload,
    GamepadStatusKind, IncrementalSha256, MAX_CHUNKED_FILE_BYTES, MAX_NATIVE_FILE_BYTES,
    ShellControlPayload, SupportChatMessagePayload, TouchEventPayload, VideoCodecConfigPayload,
    align_resume_offset, compute_upload_resume_key, sanitize_native_filename,
};
use versyxdesk_core::desktop::reconnect::{
    AUTO_RECONNECT_MAX_ATTEMPTS, compute_reconnect_backoff_ms, is_non_recoverable_disconnect_error,
};
use versyxdesk_core::types::{HostConfig, NewlineMode};

const CONTROL_RPC_TIMEOUT: Duration = Duration::from_secs(12);
const POWER_RPC_TIMEOUT: Duration = Duration::from_secs(15);
const TRANSFER_ACCEPT_TIMEOUT: Duration = Duration::from_secs(30);
const TRANSFER_IDLE_TIMEOUT: Duration = Duration::from_secs(60);
const VIDEO_DECODE_STEPDOWN_THRESHOLD: u32 = 5;
const VIDEO_STEPDOWN_GRACE_WINDOW: Duration = Duration::from_millis(1_500);
const MEDIA_QUEUE_IDR_FLUSH_AGE: Duration = Duration::from_millis(60);
const MEDIA_QUEUE_PFRAME_SHED_AGE: Duration = Duration::from_millis(120);
const MEDIA_QUEUE_HARD_MAX_ITEMS: usize = 256;
const MEDIA_QUEUE_KEYFRAME_REQ_COOLDOWN: Duration = Duration::from_millis(500);

/// Foreign callback trait implemented by iOS (`Swift`) and Android (`Kotlin`) clients to observe
/// streaming `256 KiB` chunked file uploads and resumable downloads (`<= 2 GiB`) without loading
/// large files into mobile RAM.
#[uniffi::export(with_foreign)]
pub trait MobileFileTransferObserver: Send + Sync {
    fn on_progress(&self, transfer_id: u64, bytes_transferred: u64, total_bytes: u64);
    fn on_completed(&self, transfer_id: u64, saved_path: Option<String>, sha256_hex: Option<String>);
    fn on_failed(&self, transfer_id: u64, cancelled: bool, detail: String);
}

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
    Native(Arc<DirectNativeHandle>),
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
    /// User's preferred video codec config (restored automatically on reconnect).
    user_preferred_config: MobileVideoCodecConfig,
    /// Active runtime video codec config (may reflect transient decode step-down).
    active_config: MobileVideoCodecConfig,
    active_codec: MobileActiveVideoCodec,
    monitor_errors: HashMap<u32, u32>,
    /// Post-stepdown grace window ignoring stale errors from the superseded codec until
    /// `VideoCodecStatus` confirms the new codec or `report_video_decode_ok()` fires.
    stepdown_grace: Option<(MobileActiveVideoCodec, Instant)>,
    h264_capable: bool,
}

enum MobileMediaWorkItem {
    Video(RawVideoFrame),
    TileOverlay(DecodedTileOverlay),
    RgbaFrame(MobileRgbaFrame),
}

impl MobileMediaWorkItem {
    fn monitor_index(&self) -> u32 {
        match self {
            Self::Video(v) => v.monitor_index,
            Self::TileOverlay(o) => o.monitor_index,
            Self::RgbaFrame(r) => r.monitor_index,
        }
    }
}

#[derive(Default)]
struct MobileMediaQueueState {
    queue: VecDeque<(Instant, MobileMediaWorkItem)>,
    awaiting_idr: HashSet<u32>,
    last_kf_req_at: Option<Instant>,
    closed: bool,
}

/// Wire-ordered, GOP-aware media dispatch queue driving a dedicated OS worker thread so Swift /
/// Kotlin video & tile FFI callbacks never run on Tokio worker threads and never stall `reader_task`.
struct MobileMediaQueue {
    inner: Arc<(Mutex<MobileMediaQueueState>, Condvar)>,
}

impl MobileMediaQueue {
    fn spawn(
        observer: Arc<dyn MobileSessionObserver>,
    ) -> (Arc<Self>, Option<std::thread::JoinHandle<()>>) {
        let inner = Arc::new((Mutex::new(MobileMediaQueueState::default()), Condvar::new()));
        let worker_inner = inner.clone();
        let join = std::thread::Builder::new()
            .name("vxd-mob-media".into())
            .spawn(move || {
                let (lock, cvar) = &*worker_inner;
                loop {
                    let item = {
                        let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
                        while st.queue.is_empty() && !st.closed {
                            st = cvar.wait(st).unwrap_or_else(|e| e.into_inner());
                        }
                        if let Some((_, next)) = st.queue.pop_front() {
                            next
                        } else if st.closed {
                            break;
                        } else {
                            continue;
                        }
                    };
                    match item {
                        MobileMediaWorkItem::Video(frame) => {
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
                        MobileMediaWorkItem::TileOverlay(overlay) => {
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
                        MobileMediaWorkItem::RgbaFrame(frame) => {
                            observer.on_rgba_frame(frame);
                        }
                    }
                }
            })
            .ok();
        (Arc::new(Self { inner }), join)
    }

    fn push_external(&self, item: ExternalMediaFrame, on_request_keyframe: &(dyn Fn() + Send + Sync)) {
        let mut request_kf = false;
        let (lock, cvar) = &*self.inner;
        {
            let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
            if st.closed {
                return;
            }
            let now = Instant::now();
            match item {
                ExternalMediaFrame::Video(vf) => {
                    let mon = vf.monitor_index;
                    if vf.is_keyframe {
                        st.awaiting_idr.remove(&mon);
                        let oldest_age = st
                            .queue
                            .iter()
                            .find(|(_, it)| it.monitor_index() == mon)
                            .map(|(ts, _)| now.saturating_duration_since(*ts));
                        if oldest_age.is_some_and(|age| age >= MEDIA_QUEUE_IDR_FLUSH_AGE)
                            || st.queue.len() >= MEDIA_QUEUE_HARD_MAX_ITEMS
                        {
                            st.queue.retain(|(_, it)| it.monitor_index() != mon);
                        }
                        while st.queue.len() >= MEDIA_QUEUE_HARD_MAX_ITEMS {
                            st.queue.pop_front();
                        }
                        st.queue.push_back((now, MobileMediaWorkItem::Video(vf)));
                    } else {
                        if st.awaiting_idr.contains(&mon) {
                            return;
                        }
                        let mut mon_count = 0usize;
                        let mut oldest_ts: Option<Instant> = None;
                        for (ts, it) in &st.queue {
                            if it.monitor_index() == mon {
                                mon_count += 1;
                                if oldest_ts.is_none() {
                                    oldest_ts = Some(*ts);
                                }
                            }
                        }
                        let stalled = mon_count >= 4
                            && oldest_ts.is_some_and(|ts| {
                                now.saturating_duration_since(ts) >= MEDIA_QUEUE_PFRAME_SHED_AGE
                            });
                        if stalled || st.queue.len() >= MEDIA_QUEUE_HARD_MAX_ITEMS {
                            st.queue.retain(|(_, it)| it.monitor_index() != mon);
                            st.awaiting_idr.insert(mon);
                            if st.last_kf_req_at.is_none_or(|t| {
                                now.saturating_duration_since(t) >= MEDIA_QUEUE_KEYFRAME_REQ_COOLDOWN
                            }) {
                                st.last_kf_req_at = Some(now);
                                request_kf = true;
                            }
                            drop(st);
                            if request_kf {
                                on_request_keyframe();
                            }
                            return;
                        }
                        st.queue.push_back((now, MobileMediaWorkItem::Video(vf)));
                    }
                }
                ExternalMediaFrame::TileOverlay(ov) => {
                    let mon = ov.monitor_index;
                    if !ov.is_full_frame && st.awaiting_idr.contains(&mon) {
                        return;
                    }
                    if ov.is_full_frame {
                        st.awaiting_idr.remove(&mon);
                        let oldest_age = st
                            .queue
                            .iter()
                            .find(|(_, it)| it.monitor_index() == mon)
                            .map(|(ts, _)| now.saturating_duration_since(*ts));
                        if oldest_age.is_some_and(|age| age >= MEDIA_QUEUE_IDR_FLUSH_AGE)
                            || st.queue.len() >= MEDIA_QUEUE_HARD_MAX_ITEMS
                        {
                            st.queue.retain(|(_, it)| it.monitor_index() != mon);
                        }
                        while st.queue.len() >= MEDIA_QUEUE_HARD_MAX_ITEMS {
                            st.queue.pop_front();
                        }
                    } else if st.queue.len() >= MEDIA_QUEUE_HARD_MAX_ITEMS {
                        st.queue.retain(|(_, it)| it.monitor_index() != mon);
                        st.awaiting_idr.insert(mon);
                        if st.last_kf_req_at.is_none_or(|t| {
                            now.saturating_duration_since(t) >= MEDIA_QUEUE_KEYFRAME_REQ_COOLDOWN
                        }) {
                            st.last_kf_req_at = Some(now);
                            request_kf = true;
                        }
                        drop(st);
                        if request_kf {
                            on_request_keyframe();
                        }
                        return;
                    }
                    st.queue
                        .push_back((now, MobileMediaWorkItem::TileOverlay(ov)));
                }
            }
            cvar.notify_one();
        }
    }

    fn push_rgba(&self, frame: MobileRgbaFrame) {
        let (lock, cvar) = &*self.inner;
        let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
        if st.closed {
            return;
        }
        let now = Instant::now();
        let mon = frame.monitor_index;
        let rgba_count = st
            .queue
            .iter()
            .filter(|(_, it)| matches!(it, MobileMediaWorkItem::RgbaFrame(r) if r.monitor_index == mon))
            .count();
        let oldest_rgba_stale = st
            .queue
            .iter()
            .find(|(_, it)| matches!(it, MobileMediaWorkItem::RgbaFrame(r) if r.monitor_index == mon))
            .is_some_and(|(ts, _)| now.saturating_duration_since(*ts) >= MEDIA_QUEUE_IDR_FLUSH_AGE);
        if rgba_count >= 4 || oldest_rgba_stale {
            st.queue.retain(|(_, it)| {
                !matches!(it, MobileMediaWorkItem::RgbaFrame(r) if r.monitor_index == mon)
            });
        }
        st.queue
            .push_back((now, MobileMediaWorkItem::RgbaFrame(frame)));
        cvar.notify_one();
    }

    fn close(&self, discard_pending: bool) {
        let (lock, cvar) = &*self.inner;
        let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
        st.closed = true;
        if discard_pending {
            st.queue.clear();
        }
        cvar.notify_all();
    }
}

fn spawn_audio_dispatch_thread(
    mut audio_rx: mpsc::Receiver<SessionAudioPacket>,
    observer: Arc<dyn MobileSessionObserver>,
) -> Option<std::thread::JoinHandle<()>> {
    std::thread::Builder::new()
        .name("vxd-mob-audio".into())
        .spawn(move || {
            while let Some(pkt) = audio_rx.blocking_recv() {
                match pkt {
                    SessionAudioPacket::Opus(frame) => {
                        observer.on_audio_packet(MobileAudioPacket::Opus {
                            seq: frame.seq,
                            payload: frame.payload,
                        });
                    }
                    SessionAudioPacket::PcmStereo48k { seq, samples } => {
                        observer.on_audio_packet(MobileAudioPacket::PcmStereo48k {
                            seq,
                            samples: samples.to_vec(),
                        });
                    }
                    SessionAudioPacket::FlushBarrier(_) => {}
                }
            }
        })
        .ok()
}

async fn join_worker_thread(join: Option<std::thread::JoinHandle<()>>) {
    if let Some(handle) = join {
        let _ = tokio::task::spawn_blocking(move || {
            let _ = handle.join();
        })
        .await;
    }
}

struct AttemptOutcome {
    reached_ready: bool,
    last_error: Option<String>,
}

/// RAII guard removing a transfer's cancellation entry from `active_transfer_cancels` on exit.
struct TransferCancelGuard {
    map: Arc<Mutex<HashMap<u64, watch::Sender<bool>>>>,
    transfer_id: u64,
}

impl Drop for TransferCancelGuard {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.map.lock() {
            guard.remove(&self.transfer_id);
        }
    }
}

/// Cross-platform remote desktop session supporting Versyx Native v2 (TLS 1.3 + QUIC UDP w/ TCP
/// fallback, pinned cert verification, mutual HMAC, Knock-to-Connect, auto-reconnect), Direct RDP,
/// Direct VNC, and in-process SSH jump-host tunneling.
#[derive(uniffi::Object)]
pub struct MobileDesktopSession {
    active_handle: Arc<Mutex<Option<ActiveSessionHandle>>>,
    shutdown_tx: watch::Sender<bool>,
    network_gen_tx: watch::Sender<u64>,
    video_tracker: Arc<Mutex<VideoDecodeTracker>>,
    next_transfer_id: Arc<AtomicU64>,
    active_transfer_cancels: Arc<Mutex<HashMap<u64, watch::Sender<bool>>>>,
}

impl Drop for MobileDesktopSession {
    fn drop(&mut self) {
        let _ = self.shutdown_tx.send(true);
        self.network_gen_tx.send_modify(|v| *v = v.wrapping_add(1));
        if let Ok(mut cancels) = self.active_transfer_cancels.lock() {
            for (_, tx) in cancels.drain() {
                let _ = tx.send(true);
            }
        }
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

    fn require_native_handle(&self) -> Result<Arc<DirectNativeHandle>, MobileError> {
        match self.current_handle() {
            Some(ActiveSessionHandle::Native(h)) => Ok(h),
            Some(_) => Err(MobileError::UnsupportedByHost {
                detail: "This capability requires a Versyx Native v2 session.".into(),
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
                // Never force cellular 300 kbps / 15 FPS throttling on Wi-Fi merely because the
                // client advertises mobile ABR capability; clients explicitly enable it on cellular.
                low_bandwidth_profile: false,
            });

        let active_handle = Arc::new(Mutex::new(None));
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let (network_gen_tx, network_gen_rx) = watch::channel(0u64);
        let active_conn_id = Arc::new(AtomicU64::new(0));
        let video_tracker = Arc::new(Mutex::new(VideoDecodeTracker {
            user_preferred_config: initial_vcfg.clone(),
            active_config: initial_vcfg,
            active_codec: MobileActiveVideoCodec::Tiles,
            monitor_errors: HashMap::new(),
            stepdown_grace: None,
            h264_capable: config.hardware_video_h264,
        }));

        let session = Arc::new(Self {
            active_handle: active_handle.clone(),
            shutdown_tx,
            network_gen_tx,
            video_tracker: video_tracker.clone(),
            next_transfer_id: Arc::new(AtomicU64::new(1)),
            active_transfer_cancels: Arc::new(Mutex::new(HashMap::new())),
        });

        let sup_handle = active_handle;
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
                network_gen_rx,
            )
            .await;
        });

        Ok(session)
    }

    /// Permanently disconnects the session and cancels any pending auto-reconnect backoff.
    pub fn disconnect(&self) {
        let _ = self.shutdown_tx.send(true);
        self.network_gen_tx.send_modify(|v| *v = v.wrapping_add(1));
        if let Ok(mut cancels) = self.active_transfer_cancels.lock() {
            for (_, tx) in cancels.drain() {
                let _ = tx.send(true);
            }
        }
        if let Ok(mut guard) = self.active_handle.lock()
            && let Some(h) = guard.take()
        {
            h.close();
        }
    }

    /// Signals a mobile network transition (Wi-Fi ↔ 5G / Tailscale handoff):
    /// - Monotonically bumps the reconnect wake generation so any pending backoff wakes immediately
    ///   (zero lost `Notify` permits).
    /// - On an active Versyx Native v2 session, triggers immediate QUIC RFC 9000 socket migration +
    ///   2 s dead-path probe + fresh IDR keyframe so Wi-Fi ↔ 5G transitions never hang for 30 s.
    /// - On an active Direct RDP / VNC TCP session, closes the stale interface socket so
    ///   `auto_reconnect` re-establishes immediately on the new interface.
    pub fn set_network_changed(&self) {
        self.network_gen_tx.send_modify(|v| *v = v.wrapping_add(1));
        match self.current_handle() {
            Some(ActiveSessionHandle::Native(h)) => {
                h.notify_network_changed();
                h.request_keyframe();
            }
            Some(ActiveSessionHandle::Rdp(h)) => h.close(),
            Some(ActiveSessionHandle::Vnc(h)) => h.close(),
            None => {}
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
            Some(ActiveSessionHandle::Vnc(h)) => {
                if delta_y != 0 {
                    let bit = if delta_y > 0 { 1u32 << 3 } else { 1u32 << 4 };
                    h.send_mouse(x, y, button_mask | bit);
                    h.send_mouse(x, y, button_mask);
                } else {
                    h.send_mouse(x, y, button_mask);
                }
            }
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
        let Some(handle) = self.current_handle() else {
            return;
        };
        let steps = text_to_key_events(&text, NewlineMode::Enter);
        for step in steps {
            let pressed = step.pressed != 0;
            match &handle {
                ActiveSessionHandle::Native(h) => h.send_key(step.keysym, pressed),
                ActiveSessionHandle::Rdp(h) => h.send_key(step.keysym, pressed),
                ActiveSessionHandle::Vnc(h) => h.send_key(step.keysym, pressed),
            }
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
        let Some(handle) = self.current_handle() else {
            return Ok(());
        };
        let steps = hotkey_to_key_events(&keys);
        for step in steps {
            let pressed = step.pressed != 0;
            match &handle {
                ActiveSessionHandle::Native(h) => h.send_key(step.keysym, pressed),
                ActiveSessionHandle::Rdp(h) => h.send_key(step.keysym, pressed),
                ActiveSessionHandle::Vnc(h) => h.send_key(step.keysym, pressed),
            }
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
                detail: "Direct VNC does not support clipboard images.".into(),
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
        match self.current_handle() {
            Some(ActiveSessionHandle::Rdp(_) | ActiveSessionHandle::Vnc(_)) => {
                Err(MobileError::UnsupportedByHost {
                    detail: "This capability requires a Versyx Native v2 session.".into(),
                })
            }
            Some(ActiveSessionHandle::Native(h)) => {
                // Persist preference BEFORE sending so reconnects always retain user selection.
                {
                    let mut tracker = self.video_tracker.lock().unwrap_or_else(|e| e.into_inner());
                    tracker.user_preferred_config = config.clone();
                    tracker.active_config = config.clone();
                    tracker.monitor_errors.clear();
                    tracker.stepdown_grace = None;
                }
                let payload: VideoCodecConfigPayload = config.into();
                h.set_video_codec_config(payload)
                    .map_err(MobileError::from_native_err)?;
                Ok(())
            }
            None => {
                // Persist preference while connecting/reconnecting so the next handshake applies it.
                let mut tracker = self.video_tracker.lock().unwrap_or_else(|e| e.into_inner());
                tracker.user_preferred_config = config.clone();
                tracker.active_config = config;
                tracker.monitor_errors.clear();
                tracker.stepdown_grace = None;
                Ok(())
            }
        }
    }

    /// Resets consecutive hardware video decode error counters after a healthy decoded frame.
    pub fn report_video_decode_ok(&self) {
        let mut tracker = self.video_tracker.lock().unwrap_or_else(|e| e.into_inner());
        tracker.monitor_errors.clear();
        tracker.stepdown_grace = None;
    }

    /// Reports a hardware decoder failure (iOS VideoToolbox / Android MediaCodec) for automatic
    /// per-monitor recovery: errors 1–4 request an immediate IDR keyframe; 5 consecutive errors
    /// automatically step down (`HEVC -> H.264 -> Lossless Tiles`) via `0x34 VideoCodecConfig`
    /// while preserving `user_preferred_config` so future reconnects recover hardware video.
    pub fn report_video_decode_error(
        &self,
        monitor_index: u32,
    ) -> Result<MobileVideoCodecMode, MobileError> {
        let h = self.require_native_handle()?;
        let (ignore_in_grace, should_step_down, next_cfg) = {
            let mut tracker = self.video_tracker.lock().unwrap_or_else(|e| e.into_inner());
            let now = Instant::now();
            if let Some((old_codec, until)) = tracker.stepdown_grace {
                if now < until && tracker.active_codec == old_codec {
                    (true, false, tracker.active_config.clone())
                } else {
                    tracker.stepdown_grace = None;
                    let count = tracker.monitor_errors.entry(monitor_index).or_insert(0);
                    *count = count.saturating_add(1);
                    if *count < VIDEO_DECODE_STEPDOWN_THRESHOLD {
                        (false, false, tracker.active_config.clone())
                    } else {
                        tracker.monitor_errors.clear();
                        let prev_codec = tracker.active_codec;
                        let next_mode = match (tracker.active_codec, tracker.active_config.mode) {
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
                        tracker.active_config.mode = next_mode;
                        tracker.stepdown_grace = Some((prev_codec, now + VIDEO_STEPDOWN_GRACE_WINDOW));
                        (false, true, tracker.active_config.clone())
                    }
                }
            } else {
                let count = tracker.monitor_errors.entry(monitor_index).or_insert(0);
                *count = count.saturating_add(1);
                if *count < VIDEO_DECODE_STEPDOWN_THRESHOLD {
                    (false, false, tracker.active_config.clone())
                } else {
                    tracker.monitor_errors.clear();
                    let prev_codec = tracker.active_codec;
                    let next_mode = match (tracker.active_codec, tracker.active_config.mode) {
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
                    tracker.active_config.mode = next_mode;
                    tracker.stepdown_grace = Some((prev_codec, now + VIDEO_STEPDOWN_GRACE_WINDOW));
                    (false, true, tracker.active_config.clone())
                }
            }
        };

        if ignore_in_grace {
            return Ok(next_cfg.mode);
        }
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

    /// Sends a freehand drawing annotation stroke segment (`0x39 StrokeSegment`) for attended
    /// remote support sessions.
    pub fn send_annotation_stroke(
        &self,
        stroke_id: u64,
        monitor_index: u32,
        color_rgb: u32,
        thickness_px: u8,
        points: Vec<MobileAnnotationPoint>,
        finished: bool,
    ) -> bool {
        if points.is_empty() && !finished {
            return false;
        }
        match self.current_handle() {
            Some(ActiveSessionHandle::Native(h)) => {
                h.send_annotation_event(AnnotationEventPayload::StrokeSegment {
                    stroke_id,
                    monitor_index,
                    color_rgb,
                    thickness_px,
                    points: points.into_iter().map(Into::into).collect(),
                    finished,
                })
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
                detail: resp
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

    pub async fn create_remote_dir(
        &self,
        parent_path: String,
        name: String,
    ) -> Result<MobileFileBrowserResponse, MobileError> {
        let h = self.require_native_handle()?;
        let resp = h
            .request_file_browser(
                FileBrowserOp::CreateDir { parent_path, name },
                CONTROL_RPC_TIMEOUT,
            )
            .await
            .map_err(MobileError::from_native_err)?;
        Ok(resp.into())
    }

    pub async fn rename_remote_entry(
        &self,
        path: String,
        new_name: String,
    ) -> Result<MobileFileBrowserResponse, MobileError> {
        let h = self.require_native_handle()?;
        let resp = h
            .request_file_browser(
                FileBrowserOp::Rename { path, new_name },
                CONTROL_RPC_TIMEOUT,
            )
            .await
            .map_err(MobileError::from_native_err)?;
        Ok(resp.into())
    }

    pub async fn delete_remote_entry(
        &self,
        path: String,
    ) -> Result<MobileFileBrowserResponse, MobileError> {
        let h = self.require_native_handle()?;
        let resp = h
            .request_file_browser(FileBrowserOp::Delete { path }, CONTROL_RPC_TIMEOUT)
            .await
            .map_err(MobileError::from_native_err)?;
        Ok(resp.into())
    }

    pub async fn walk_remote_folder(
        &self,
        base_dir: Option<String>,
        folder_name: String,
        cursor: u32,
        max_entries: u16,
    ) -> Result<MobileFileBrowserResponse, MobileError> {
        let h = self.require_native_handle()?;
        let resp = h
            .request_file_browser(
                FileBrowserOp::WalkFolder {
                    base_dir,
                    folder_name,
                    cursor,
                    max_entries,
                },
                CONTROL_RPC_TIMEOUT,
            )
            .await
            .map_err(MobileError::from_native_err)?;
        Ok(resp.into())
    }

    // ------------------------------------------------------------------------
    // Streaming 256 KiB Chunked Resumable File Transfers (<= 2 GiB, SHA-256)
    // ------------------------------------------------------------------------

    /// Allocates a unique monotonic transfer ID to pass into [`Self::upload_file_chunked`] or
    /// [`Self::download_file_chunked`] so mobile UIs can wire a live Cancel button immediately.
    pub fn allocate_transfer_id(&self) -> u64 {
        self.next_transfer_id.fetch_add(1, Ordering::Relaxed)
    }

    /// Cancels an active chunked upload or download and notifies the remote host.
    pub fn cancel_file_transfer(&self, transfer_id: u64) -> Result<(), MobileError> {
        if let Ok(cancels) = self.active_transfer_cancels.lock()
            && let Some(tx) = cancels.get(&transfer_id)
        {
            let _ = tx.send(true);
        }
        if let Some(ActiveSessionHandle::Native(h)) = self.current_handle() {
            let _ = h.send_file_transfer_cancel(transfer_id, Some("Cancelled by user.".into()));
        }
        Ok(())
    }

    /// Streams a local file (`<= 2 GiB`) to the remote Versyx Native v2 host in `256 KiB` chunks
    /// with full SHA-256 verification and automatic chunk-aligned resume continuity (zero loading
    /// the entire file into RAM). Rejects symlinks and non-regular files.
    pub async fn upload_file_chunked(
        &self,
        transfer_id: u64,
        local_path: String,
        filename: String,
        remote_dir: Option<String>,
        relative_path: Option<String>,
        observer: Option<Arc<dyn MobileFileTransferObserver>>,
    ) -> Result<MobileChunkedTransferResult, MobileError> {
        let h = self.require_native_handle()?;
        let clean_name = sanitize_native_filename(&filename).map_err(MobileError::invalid)?;
        let src_path = PathBuf::from(local_path.trim());
        if src_path.as_os_str().is_empty() {
            return Err(MobileError::invalid("Local upload file path cannot be empty."));
        }
        let tid = if transfer_id == 0 {
            self.allocate_transfer_id()
        } else {
            transfer_id
        };

        let (cancel_tx, mut cancel_rx) = watch::channel(false);
        {
            let mut cancels = self
                .active_transfer_cancels
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if cancels.contains_key(&tid) {
                return Err(MobileError::Conflict {
                    detail: format!("Transfer ID {tid} is already active."),
                });
            }
            cancels.insert(tid, cancel_tx);
        }
        let _cancel_guard = TransferCancelGuard {
            map: self.active_transfer_cancels.clone(),
            transfer_id: tid,
        };

        let hash_cancel = cancel_rx.clone();
        let prep_res = tokio::task::spawn_blocking(move || {
            open_and_hash_local_upload_file(&src_path, &hash_cancel)
        })
        .await
        .map_err(|e| MobileError::Internal {
            detail: format!("Upload file prepare task failed: {e}"),
        });
        let (file, total_bytes, file_sha256) = match prep_res {
            Ok(Ok(vals)) => vals,
            Ok(Err(err)) => {
                let cancelled = *cancel_rx.borrow();
                notify_transfer_failed(&observer, tid, cancelled, &err);
                return Err(err);
            }
            Err(err) => {
                notify_transfer_failed(&observer, tid, false, &err);
                return Err(err);
            }
        };

        if *cancel_rx.borrow() {
            let err = MobileError::Disconnected {
                detail: "Upload cancelled by user.".into(),
            };
            notify_transfer_failed(&observer, tid, true, &err);
            return Err(err);
        }

        let (mut wire_rx, _sink_guard) = h
            .register_transfer_sink(tid)
            .map_err(MobileError::from_native_err)?;

        let remote_scope = remote_dir.as_deref().unwrap_or("");
        let rel_or_name = relative_path.as_deref().unwrap_or(&clean_name);
        let resume_key = compute_upload_resume_key(remote_scope, rel_or_name, total_bytes, &file_sha256);

        if let Err(err) = h.send_file_transfer_begin(FileTransferBeginPayload {
            transfer_id: tid,
            direction: FileTransferDirection::Upload,
            filename: clean_name.clone(),
            total_bytes,
            sha256: Some(file_sha256.clone()),
            relative_path,
            remote_dir,
            resume_key: Some(resume_key),
            resume_offset: None,
            resume_prefix_sha256: None,
        }) {
            let mapped = MobileError::from_native_err(err);
            notify_transfer_failed(&observer, tid, false, &mapped);
            return Err(mapped);
        }

        // 1. Wait for host FileTransferPhase::Accepted (with optional chunk-aligned resume offset).
        let accepted = wait_for_transfer_accepted(&mut wire_rx, &mut cancel_rx, &h, tid).await;
        let (start_offset, host_prefix_sha) = match accepted {
            Ok((ev_offset, ev_prefix)) => (ev_offset, ev_prefix),
            Err((cancelled, err)) => {
                notify_transfer_failed(&observer, tid, cancelled, &err);
                return Err(err);
            }
        };

        let file = Arc::new(Mutex::new(file));
        if start_offset > 0 {
            if start_offset > total_bytes || !start_offset.is_multiple_of(FILE_CHUNK_SIZE as u64) {
                let _ = h.send_file_transfer_cancel(tid, Some("Invalid resume offset.".into()));
                let err = MobileError::Internal {
                    detail: format!(
                        "Host returned unaligned or out-of-range upload resume offset {start_offset}."
                    ),
                };
                notify_transfer_failed(&observer, tid, false, &err);
                return Err(err);
            }
            let Some(expected_prefix) = host_prefix_sha else {
                let _ = h.send_file_transfer_cancel(tid, Some("Missing resume prefix digest.".into()));
                let err = MobileError::Internal {
                    detail: "Host requested upload resume without prefix SHA-256 verification."
                        .into(),
                };
                notify_transfer_failed(&observer, tid, false, &err);
                return Err(err);
            };
            let f_clone = file.clone();
            let prefix_cancel = cancel_rx.clone();
            let local_prefix_res = tokio::task::spawn_blocking(move || {
                hash_file_prefix(&f_clone, start_offset, &prefix_cancel)
            })
            .await
            .map_err(|e| MobileError::Internal {
                detail: format!("Upload resume prefix check failed: {e}"),
            });
            let local_prefix = match local_prefix_res {
                Ok(Ok(hex)) => hex,
                Ok(Err(err)) => {
                    let cancelled = *cancel_rx.borrow();
                    if cancelled {
                        let _ = h.send_file_transfer_cancel(tid, Some("Cancelled by user.".into()));
                    }
                    notify_transfer_failed(&observer, tid, cancelled, &err);
                    return Err(err);
                }
                Err(err) => {
                    notify_transfer_failed(&observer, tid, false, &err);
                    return Err(err);
                }
            };
            if !local_prefix.eq_ignore_ascii_case(&expected_prefix) {
                let _ = h.send_file_transfer_cancel(tid, Some("Resume prefix mismatch.".into()));
                let err = MobileError::Conflict {
                    detail: "Upload resume prefix SHA-256 mismatch; retry fresh.".into(),
                };
                notify_transfer_failed(&observer, tid, false, &err);
                return Err(err);
            }
        }

        if let Some(ref obs) = observer {
            obs.on_progress(tid, start_offset, total_bytes);
        }

        // 2. Stream 256 KiB chunks from `start_offset..total_bytes` without buffering whole file.
        let mut offset = start_offset;
        let mut seq: u32 = (start_offset / FILE_CHUNK_SIZE as u64) as u32;
        let mut last_progress = Instant::now();

        loop {
            if *cancel_rx.borrow() {
                let _ = h.send_file_transfer_cancel(tid, Some("Cancelled by user.".into()));
                let err = MobileError::Disconnected {
                    detail: "Upload cancelled by user.".into(),
                };
                notify_transfer_failed(&observer, tid, true, &err);
                return Err(err);
            }

            // Drain any early terminal error/cancel event from the host before sending next chunk.
            while let Ok(msg) = wire_rx.try_recv() {
                if let FileTransferWireMessage::Event(ev) = msg {
                    match ev.phase {
                        FileTransferPhase::Failed => {
                            let err = MobileError::Internal {
                                detail: ev
                                    .error
                                    .unwrap_or_else(|| "Remote host rejected upload.".into()),
                            };
                            notify_transfer_failed(&observer, tid, false, &err);
                            return Err(err);
                        }
                        FileTransferPhase::Cancelled => {
                            let err = MobileError::Disconnected {
                                detail: ev
                                    .error
                                    .unwrap_or_else(|| "Upload cancelled by remote host.".into()),
                            };
                            notify_transfer_failed(&observer, tid, true, &err);
                            return Err(err);
                        }
                        FileTransferPhase::Completed => {
                            let res = MobileChunkedTransferResult {
                                transfer_id: tid,
                                bytes_transferred: total_bytes,
                                total_bytes,
                                saved_path: ev.saved_path.clone(),
                                sha256_hex: ev.sha256.clone().or(Some(file_sha256)),
                                resumed_from_bytes: start_offset,
                            };
                            if let Some(ref obs) = observer {
                                obs.on_progress(tid, total_bytes, total_bytes);
                                obs.on_completed(tid, res.saved_path.clone(), res.sha256_hex.clone());
                            }
                            return Ok(res);
                        }
                        _ => {}
                    }
                }
            }

            let remaining = total_bytes.saturating_sub(offset);
            let to_read = (remaining as usize).min(FILE_CHUNK_SIZE);
            let data = if to_read == 0 {
                Vec::new()
            } else {
                let f_clone = file.clone();
                let read_offset = offset;
                let read_res =
                    tokio::task::spawn_blocking(move || read_file_chunk(&f_clone, read_offset, to_read))
                        .await
                        .map_err(|e| MobileError::Internal {
                            detail: format!("Upload chunk read task failed: {e}"),
                        });
                match read_res {
                    Ok(Ok(bytes)) => bytes,
                    Ok(Err(err)) | Err(err) => {
                        let _ = h.send_file_transfer_cancel(
                            tid,
                            Some("Failed reading upload source file.".into()),
                        );
                        notify_transfer_failed(&observer, tid, false, &err);
                        return Err(err);
                    }
                }
            };
            if to_read > 0 && data.len() < to_read {
                let _ = h.send_file_transfer_cancel(
                    tid,
                    Some("Upload source file truncated.".into()),
                );
                let err = MobileError::Conflict {
                    detail: "Upload source file changed size while transferring; please retry."
                        .into(),
                };
                notify_transfer_failed(&observer, tid, false, &err);
                return Err(err);
            }
            let next_offset = offset.saturating_add(data.len() as u64);
            let eof = next_offset >= total_bytes;

            let send_res = tokio::select! {
                biased;
                _ = cancel_rx.changed() => {
                    let _ = h.send_file_transfer_cancel(tid, Some("Cancelled by user.".into()));
                    let err = MobileError::Disconnected {
                        detail: "Upload cancelled by user.".into(),
                    };
                    notify_transfer_failed(&observer, tid, true, &err);
                    return Err(err);
                }
                res = h.send_file_chunk_upload(FileChunkPayload {
                    transfer_id: tid,
                    seq,
                    offset,
                    eof,
                    data,
                }) => res,
            };

            if let Err(err) = send_res {
                let mapped = MobileError::from_native_err(err);
                notify_transfer_failed(&observer, tid, false, &mapped);
                return Err(mapped);
            }

            offset = next_offset;
            seq = seq.saturating_add(1);
            if eof || last_progress.elapsed() >= Duration::from_millis(100) {
                last_progress = Instant::now();
                if let Some(ref obs) = observer {
                    obs.on_progress(tid, offset, total_bytes);
                }
            }
            if eof {
                break;
            }
        }

        // 3. Wait for host SHA-256 verification and FileTransferPhase::Completed.
        loop {
            let next = tokio::select! {
                biased;
                _ = cancel_rx.changed() => {
                    let _ = h.send_file_transfer_cancel(tid, Some("Cancelled by user.".into()));
                    let err = MobileError::Disconnected {
                        detail: "Upload cancelled by user.".into(),
                    };
                    notify_transfer_failed(&observer, tid, true, &err);
                    return Err(err);
                }
                res = tokio::time::timeout(TRANSFER_IDLE_TIMEOUT, wire_rx.recv()) => res,
            };
            match next {
                Ok(Some(FileTransferWireMessage::Event(ev))) => match ev.phase {
                    FileTransferPhase::Completed => {
                        let res = MobileChunkedTransferResult {
                            transfer_id: tid,
                            bytes_transferred: total_bytes,
                            total_bytes,
                            saved_path: ev.saved_path.clone(),
                            sha256_hex: ev.sha256.clone().or(Some(file_sha256)),
                            resumed_from_bytes: start_offset,
                        };
                        if let Some(ref obs) = observer {
                            obs.on_progress(tid, total_bytes, total_bytes);
                            obs.on_completed(tid, res.saved_path.clone(), res.sha256_hex.clone());
                        }
                        return Ok(res);
                    }
                    FileTransferPhase::Failed => {
                        let err = MobileError::Internal {
                            detail: ev
                                .error
                                .unwrap_or_else(|| "Remote host upload verification failed.".into()),
                        };
                        notify_transfer_failed(&observer, tid, false, &err);
                        return Err(err);
                    }
                    FileTransferPhase::Cancelled => {
                        let err = MobileError::Disconnected {
                            detail: ev
                                .error
                                .unwrap_or_else(|| "Upload cancelled by remote host.".into()),
                        };
                        notify_transfer_failed(&observer, tid, true, &err);
                        return Err(err);
                    }
                    FileTransferPhase::Progress | FileTransferPhase::Accepted => {}
                },
                Ok(Some(FileTransferWireMessage::Chunk(_))) => {}
                Ok(None) => {
                    let err = MobileError::disconnected(
                        "Connection closed before host confirmed upload completion.",
                    );
                    notify_transfer_failed(&observer, tid, false, &err);
                    return Err(err);
                }
                Err(_) => {
                    let err = MobileError::Timeout {
                        detail: "Timed out waiting for host upload completion.".into(),
                    };
                    notify_transfer_failed(&observer, tid, false, &err);
                    return Err(err);
                }
            }
        }
    }

    /// Streams a remote file (`<= 2 GiB`) from the Versyx Native v2 host directly into a local
    /// `<local_dest_path>.vxdpart` staging file with automatic chunk-aligned resume, full SHA-256
    /// integrity verification, and atomic rename to `local_dest_path` on completion.
    pub async fn download_file_chunked(
        &self,
        transfer_id: u64,
        remote_filename: String,
        remote_dir: Option<String>,
        local_dest_path: String,
        observer: Option<Arc<dyn MobileFileTransferObserver>>,
    ) -> Result<MobileChunkedTransferResult, MobileError> {
        let h = self.require_native_handle()?;
        let clean_name = sanitize_native_filename(&remote_filename).map_err(MobileError::invalid)?;
        let dest_path = PathBuf::from(local_dest_path.trim());
        if dest_path.as_os_str().is_empty() {
            return Err(MobileError::invalid(
                "Local destination file path cannot be empty.",
            ));
        }
        let part_path = make_vxdpart_path(&dest_path);
        let tid = if transfer_id == 0 {
            self.allocate_transfer_id()
        } else {
            transfer_id
        };

        let (cancel_tx, mut cancel_rx) = watch::channel(false);
        {
            let mut cancels = self
                .active_transfer_cancels
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if cancels.contains_key(&tid) {
                return Err(MobileError::Conflict {
                    detail: format!("Transfer ID {tid} is already active."),
                });
            }
            cancels.insert(tid, cancel_tx);
        }
        let _cancel_guard = TransferCancelGuard {
            map: self.active_transfer_cancels.clone(),
            transfer_id: tid,
        };

        let dest_check = dest_path.clone();
        let part_check = part_path.clone();
        let probe_cancel = cancel_rx.clone();
        let probe_res = tokio::task::spawn_blocking(move || {
            probe_local_download_part(&dest_check, &part_check, &probe_cancel)
        })
        .await
        .map_err(|e| MobileError::Internal {
            detail: format!("Download staging probe failed: {e}"),
        });
        let (probe_offset, probe_prefix_sha) = match probe_res {
            Ok(Ok(vals)) => vals,
            Ok(Err(err)) => {
                let cancelled = *cancel_rx.borrow();
                notify_transfer_failed(&observer, tid, cancelled, &err);
                return Err(err);
            }
            Err(err) => {
                notify_transfer_failed(&observer, tid, false, &err);
                return Err(err);
            }
        };

        if *cancel_rx.borrow() {
            let err = MobileError::Disconnected {
                detail: "Download cancelled by user.".into(),
            };
            notify_transfer_failed(&observer, tid, true, &err);
            return Err(err);
        }

        let (mut wire_rx, _sink_guard) = h
            .register_transfer_sink(tid)
            .map_err(MobileError::from_native_err)?;

        let mut rk = IncrementalSha256::new();
        rk.update(b"VXD-MOBILE-DN-V1\0");
        rk.update(remote_dir.as_deref().unwrap_or("").as_bytes());
        rk.update(b"\0");
        rk.update(clean_name.as_bytes());
        rk.update(b"\0");
        rk.update(dest_path.to_string_lossy().as_bytes());
        let resume_key = rk.finalize_hex();

        if let Err(err) = h.send_file_transfer_begin(FileTransferBeginPayload {
            transfer_id: tid,
            direction: FileTransferDirection::Download,
            filename: clean_name.clone(),
            total_bytes: 0,
            sha256: None,
            relative_path: None,
            remote_dir,
            resume_key: Some(resume_key),
            resume_offset: (probe_offset > 0).then_some(probe_offset),
            resume_prefix_sha256: probe_prefix_sha,
        }) {
            let mapped = MobileError::from_native_err(err);
            notify_transfer_failed(&observer, tid, false, &mapped);
            return Err(mapped);
        }

        // 1. Wait for host FileTransferPhase::Accepted with authoritative total_bytes & resume_offset.
        let (total_bytes, accepted_offset) = match wait_for_download_accepted(
            &mut wire_rx,
            &mut cancel_rx,
            &h,
            tid,
        )
        .await
        {
            Ok(vals) => vals,
            Err((cancelled, err)) => {
                notify_transfer_failed(&observer, tid, cancelled, &err);
                return Err(err);
            }
        };

        if total_bytes > MAX_CHUNKED_FILE_BYTES {
            let _ = h.send_file_transfer_cancel(tid, Some("File exceeds 2 GiB cap.".into()));
            let err = MobileError::InvalidArgument {
                detail: format!(
                    "Remote file size ({total_bytes} bytes) exceeds 2 GiB chunked transfer limit."
                ),
            };
            notify_transfer_failed(&observer, tid, false, &err);
            return Err(err);
        }
        if accepted_offset > probe_offset
            || accepted_offset > total_bytes
            || !accepted_offset.is_multiple_of(FILE_CHUNK_SIZE as u64)
        {
            let _ = h.send_file_transfer_cancel(tid, Some("Invalid resume offset.".into()));
            let err = MobileError::Internal {
                detail: format!(
                    "Host accepted invalid download resume offset {accepted_offset} (local aligned {probe_offset})."
                ),
            };
            notify_transfer_failed(&observer, tid, false, &err);
            return Err(err);
        }

        let part_open = part_path.clone();
        let seed_cancel = cancel_rx.clone();
        let seed_res = tokio::task::spawn_blocking(move || {
            open_and_seed_download_part(&part_open, accepted_offset, &seed_cancel)
        })
        .await
        .map_err(|e| MobileError::Internal {
            detail: format!("Failed preparing download part file: {e}"),
        });
        let (part_file, hasher) = match seed_res {
            Ok(Ok(vals)) => vals,
            Ok(Err(err)) => {
                let cancelled = *cancel_rx.borrow();
                if cancelled {
                    let _ = h.send_file_transfer_cancel(tid, Some("Cancelled by user.".into()));
                }
                notify_transfer_failed(&observer, tid, cancelled, &err);
                return Err(err);
            }
            Err(err) => {
                notify_transfer_failed(&observer, tid, false, &err);
                return Err(err);
            }
        };
        let part_state = Arc::new(Mutex::new((part_file, hasher)));
        let mut written: u64 = accepted_offset;
        let mut last_progress = Instant::now();

        if let Some(ref obs) = observer {
            obs.on_progress(tid, written, total_bytes);
        }

        // 2. Receive incoming chunks and write directly to `.vxdpart` while updating SHA-256
        //    off the Tokio async executor.
        loop {
            let next = tokio::select! {
                biased;
                _ = cancel_rx.changed() => {
                    let _ = h.send_file_transfer_cancel(tid, Some("Cancelled by user.".into()));
                    let err = MobileError::Disconnected {
                        detail: "Download cancelled by user.".into(),
                    };
                    notify_transfer_failed(&observer, tid, true, &err);
                    return Err(err);
                }
                res = tokio::time::timeout(TRANSFER_IDLE_TIMEOUT, wire_rx.recv()) => res,
            };

            match next {
                Ok(Some(FileTransferWireMessage::Chunk(chunk))) => {
                    if chunk.offset != written {
                        let _ = h.send_file_transfer_cancel(tid, Some("Out-of-order chunk.".into()));
                        drop(part_state);
                        remove_file_off_executor(part_path).await;
                        let err = MobileError::Internal {
                            detail: format!(
                                "Out-of-order download chunk offset {} (expected {written}).",
                                chunk.offset
                            ),
                        };
                        notify_transfer_failed(&observer, tid, false, &err);
                        return Err(err);
                    }
                    let next_written = written.saturating_add(chunk.data.len() as u64);
                    if next_written > total_bytes || next_written > MAX_CHUNKED_FILE_BYTES {
                        let _ = h.send_file_transfer_cancel(tid, Some("Download overflow.".into()));
                        drop(part_state);
                        remove_file_off_executor(part_path).await;
                        let err = MobileError::Internal {
                            detail: "Incoming download chunks exceeded declared file size.".into(),
                        };
                        notify_transfer_failed(&observer, tid, false, &err);
                        return Err(err);
                    }
                    if !chunk.data.is_empty() {
                        let ps = part_state.clone();
                        let bytes = chunk.data;
                        let write_res =
                            tokio::task::spawn_blocking(move || write_and_hash_file_chunk(&ps, &bytes))
                                .await
                                .map_err(|e| MobileError::Internal {
                                    detail: format!("Download write task failed: {e}"),
                                });
                        match write_res {
                            Ok(Ok(())) => {}
                            Ok(Err(err)) | Err(err) => {
                                let _ = h.send_file_transfer_cancel(
                                    tid,
                                    Some("Failed writing local download chunk.".into()),
                                );
                                notify_transfer_failed(&observer, tid, false, &err);
                                return Err(err);
                            }
                        }
                    }
                    written = next_written;
                    if chunk.eof || last_progress.elapsed() >= Duration::from_millis(100) {
                        last_progress = Instant::now();
                        if let Some(ref obs) = observer {
                            obs.on_progress(tid, written, total_bytes);
                        }
                    }
                }
                Ok(Some(FileTransferWireMessage::Event(ev))) => match ev.phase {
                    FileTransferPhase::Completed => {
                        if written != total_bytes {
                            drop(part_state);
                            remove_file_off_executor(part_path).await;
                            let err = MobileError::Internal {
                                detail: format!(
                                    "Download incomplete: received {written} of {total_bytes} bytes."
                                ),
                            };
                            notify_transfer_failed(&observer, tid, false, &err);
                            return Err(err);
                        }
                        let ps_sync = part_state.clone();
                        let sync_res = tokio::task::spawn_blocking(move || {
                            let mut guard = ps_sync.lock().unwrap_or_else(|e| e.into_inner());
                            guard.0.sync_all().map_err(|e| MobileError::Internal {
                                detail: format!("Failed syncing downloaded file: {e}"),
                            })?;
                            let final_hasher =
                                std::mem::replace(&mut guard.1, IncrementalSha256::new());
                            Ok::<String, MobileError>(final_hasher.finalize_hex())
                        })
                        .await
                        .map_err(|e| MobileError::Internal {
                            detail: format!("Download sync task failed: {e}"),
                        });
                        let computed_sha = match sync_res {
                            Ok(Ok(hex)) => hex,
                            Ok(Err(err)) | Err(err) => {
                                notify_transfer_failed(&observer, tid, false, &err);
                                return Err(err);
                            }
                        };
                        let Some(ref expected_sha) = ev.sha256 else {
                            drop(part_state);
                            remove_file_off_executor(part_path).await;
                            let err = MobileError::Internal {
                                detail:
                                    "Remote host completed download without SHA-256 verification digest."
                                        .into(),
                            };
                            notify_transfer_failed(&observer, tid, false, &err);
                            return Err(err);
                        };
                        if !computed_sha.eq_ignore_ascii_case(expected_sha) {
                            drop(part_state);
                            remove_file_off_executor(part_path).await;
                            let err = MobileError::Internal {
                                detail: "Downloaded file SHA-256 verification mismatch.".into(),
                            };
                            notify_transfer_failed(&observer, tid, false, &err);
                            return Err(err);
                        }
                        // Close file handle before atomic rename (required on Windows).
                        drop(part_state);
                        let from = part_path.clone();
                        let to = dest_path.clone();
                        let finalize_res = tokio::task::spawn_blocking(move || {
                            if let Ok(meta) = std::fs::symlink_metadata(&to) {
                                if meta.file_type().is_symlink() || meta.is_dir() {
                                    return Err(MobileError::invalid(
                                        "Refusing to overwrite symlink or directory destination.",
                                    ));
                                }
                                #[cfg(windows)]
                                {
                                    let _ = std::fs::remove_file(&to);
                                }
                            }
                            std::fs::rename(&from, &to).map_err(|e| MobileError::Internal {
                                detail: format!("Failed finalizing downloaded file: {e}"),
                            })
                        })
                        .await
                        .map_err(|e| MobileError::Internal {
                            detail: format!("Download finalize task failed: {e}"),
                        });
                        match finalize_res {
                            Ok(Ok(())) => {}
                            Ok(Err(err)) | Err(err) => {
                                notify_transfer_failed(&observer, tid, false, &err);
                                return Err(err);
                            }
                        }

                        let saved = dest_path.to_string_lossy().into_owned();
                        let res = MobileChunkedTransferResult {
                            transfer_id: tid,
                            bytes_transferred: written,
                            total_bytes,
                            saved_path: Some(saved.clone()),
                            sha256_hex: Some(computed_sha.clone()),
                            resumed_from_bytes: accepted_offset,
                        };
                        if let Some(ref obs) = observer {
                            obs.on_progress(tid, written, total_bytes);
                            obs.on_completed(tid, Some(saved), Some(computed_sha));
                        }
                        return Ok(res);
                    }
                    FileTransferPhase::Failed => {
                        if written == 0 {
                            drop(part_state);
                            remove_file_off_executor(part_path).await;
                        }
                        let err = MobileError::Internal {
                            detail: ev
                                .error
                                .unwrap_or_else(|| "Remote host download failed.".into()),
                        };
                        notify_transfer_failed(&observer, tid, false, &err);
                        return Err(err);
                    }
                    FileTransferPhase::Cancelled => {
                        let err = MobileError::Disconnected {
                            detail: ev
                                .error
                                .unwrap_or_else(|| "Download cancelled by remote host.".into()),
                        };
                        notify_transfer_failed(&observer, tid, true, &err);
                        return Err(err);
                    }
                    FileTransferPhase::Progress | FileTransferPhase::Accepted => {}
                },
                Ok(None) => {
                    let err = MobileError::disconnected(
                        "Connection closed during download (partial file retained for resume).",
                    );
                    notify_transfer_failed(&observer, tid, false, &err);
                    return Err(err);
                }
                Err(_) => {
                    let err = MobileError::Timeout {
                        detail: "Timed out waiting for download chunk (partial file retained for resume)."
                            .into(),
                    };
                    notify_transfer_failed(&observer, tid, false, &err);
                    return Err(err);
                }
            }
        }
    }
}

// ============================================================================
// Chunked Transfer Streaming Helpers (Off-Executor Disk I/O)
// ============================================================================

fn notify_transfer_failed(
    observer: &Option<Arc<dyn MobileFileTransferObserver>>,
    transfer_id: u64,
    cancelled: bool,
    err: &MobileError,
) {
    if let Some(obs) = observer {
        obs.on_failed(transfer_id, cancelled, err.to_string());
    }
}

fn make_vxdpart_path(dest: &Path) -> PathBuf {
    let mut os = OsString::from(dest.as_os_str());
    os.push(".vxdpart");
    PathBuf::from(os)
}

async fn remove_file_off_executor(path: PathBuf) {
    let _ = tokio::task::spawn_blocking(move || std::fs::remove_file(&path)).await;
}

fn open_and_hash_local_upload_file(
    path: &Path,
    cancel_rx: &watch::Receiver<bool>,
) -> Result<(std::fs::File, u64, String), MobileError> {
    if *cancel_rx.borrow() {
        return Err(MobileError::Disconnected {
            detail: "Upload cancelled by user.".into(),
        });
    }
    let sym = std::fs::symlink_metadata(path).map_err(|e| {
        MobileError::invalid(format!("Unable to inspect local upload file: {e}"))
    })?;
    if sym.file_type().is_symlink() || !sym.is_file() {
        return Err(MobileError::invalid(
            "Refusing to upload symlink, directory, or non-regular file.",
        ));
    }
    let mut file = std::fs::File::open(path).map_err(|e| {
        MobileError::invalid(format!("Unable to open local upload file: {e}"))
    })?;
    let meta = file.metadata().map_err(|e| MobileError::Internal {
        detail: format!("Unable to read opened upload file metadata: {e}"),
    })?;
    if !meta.is_file() {
        return Err(MobileError::invalid("Opened upload target is not a regular file."));
    }
    let total_bytes = meta.len();
    if total_bytes > MAX_CHUNKED_FILE_BYTES {
        return Err(MobileError::invalid(format!(
            "Local file ({total_bytes} bytes) exceeds 2 GiB chunked transfer limit."
        )));
    }
    let mut hasher = IncrementalSha256::new();
    let mut buf = vec![0u8; FILE_CHUNK_SIZE];
    let mut hashed = 0u64;
    loop {
        if *cancel_rx.borrow() {
            return Err(MobileError::Disconnected {
                detail: "Upload cancelled by user.".into(),
            });
        }
        let n = file.read(&mut buf).map_err(|e| MobileError::Internal {
            detail: format!("Failed hashing upload file: {e}"),
        })?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        hashed = hashed.saturating_add(n as u64);
        if hashed > total_bytes {
            return Err(MobileError::Conflict {
                detail: "Upload source file grew while hashing; please retry.".into(),
            });
        }
    }
    file.seek(SeekFrom::Start(0))
        .map_err(|e| MobileError::Internal {
            detail: format!("Failed rewinding upload file: {e}"),
        })?;
    Ok((file, hashed, hasher.finalize_hex()))
}

fn hash_file_prefix(
    file: &Arc<Mutex<std::fs::File>>,
    prefix_bytes: u64,
    cancel_rx: &watch::Receiver<bool>,
) -> Result<String, MobileError> {
    let mut guard = file.lock().unwrap_or_else(|e| e.into_inner());
    guard
        .seek(SeekFrom::Start(0))
        .map_err(|e| MobileError::Internal {
            detail: format!("Failed seeking file for resume check: {e}"),
        })?;
    let mut hasher = IncrementalSha256::new();
    let mut buf = vec![0u8; FILE_CHUNK_SIZE];
    let mut remaining = prefix_bytes;
    while remaining > 0 {
        if *cancel_rx.borrow() {
            return Err(MobileError::Disconnected {
                detail: "Upload cancelled by user.".into(),
            });
        }
        let want = (remaining as usize).min(buf.len());
        let n = guard
            .read(&mut buf[..want])
            .map_err(|e| MobileError::Internal {
                detail: format!("Failed reading file prefix for resume check: {e}"),
            })?;
        if n == 0 {
            return Err(MobileError::Internal {
                detail: "Unexpected EOF while verifying upload resume prefix.".into(),
            });
        }
        hasher.update(&buf[..n]);
        remaining -= n as u64;
    }
    Ok(hasher.finalize_hex())
}

fn read_file_chunk(
    file: &Arc<Mutex<std::fs::File>>,
    offset: u64,
    len: usize,
) -> Result<Vec<u8>, MobileError> {
    let mut guard = file.lock().unwrap_or_else(|e| e.into_inner());
    guard
        .seek(SeekFrom::Start(offset))
        .map_err(|e| MobileError::Internal {
            detail: format!("Failed seeking upload file to offset {offset}: {e}"),
        })?;
    let mut out = vec![0u8; len];
    let mut filled = 0usize;
    while filled < len {
        let n = guard
            .read(&mut out[filled..])
            .map_err(|e| MobileError::Internal {
                detail: format!("Failed reading upload chunk: {e}"),
            })?;
        if n == 0 {
            break;
        }
        filled += n;
    }
    out.truncate(filled);
    Ok(out)
}

fn probe_local_download_part(
    dest_path: &Path,
    part_path: &Path,
    cancel_rx: &watch::Receiver<bool>,
) -> Result<(u64, Option<String>), MobileError> {
    if *cancel_rx.borrow() {
        return Err(MobileError::Disconnected {
            detail: "Download cancelled by user.".into(),
        });
    }
    if let Ok(meta) = std::fs::symlink_metadata(dest_path)
        && (meta.file_type().is_symlink() || meta.is_dir())
    {
        return Err(MobileError::invalid(
            "Destination path must not be a symlink or directory.",
        ));
    }
    let Ok(part_meta) = std::fs::symlink_metadata(part_path) else {
        return Ok((0, None));
    };
    if part_meta.file_type().is_symlink() || !part_meta.is_file() {
        return Err(MobileError::invalid(
            "Refusing to resume download into symlink or non-regular staging path.",
        ));
    }
    let aligned = align_resume_offset(part_meta.len());
    if aligned == 0 {
        return Ok((0, None));
    }
    let mut f = std::fs::File::open(part_path).map_err(|e| MobileError::Internal {
        detail: format!("Failed opening existing download staging file: {e}"),
    })?;
    let mut hasher = IncrementalSha256::new();
    let mut buf = vec![0u8; FILE_CHUNK_SIZE];
    let mut remaining = aligned;
    while remaining > 0 {
        if *cancel_rx.borrow() {
            return Err(MobileError::Disconnected {
                detail: "Download cancelled by user.".into(),
            });
        }
        let want = (remaining as usize).min(buf.len());
        let n = f.read(&mut buf[..want]).map_err(|e| MobileError::Internal {
            detail: format!("Failed hashing existing download staging prefix: {e}"),
        })?;
        if n == 0 {
            return Ok((0, None));
        }
        hasher.update(&buf[..n]);
        remaining -= n as u64;
    }
    Ok((aligned, Some(hasher.finalize_hex())))
}

fn open_and_seed_download_part(
    part_path: &Path,
    accepted_offset: u64,
    cancel_rx: &watch::Receiver<bool>,
) -> Result<(std::fs::File, IncrementalSha256), MobileError> {
    if *cancel_rx.borrow() {
        return Err(MobileError::Disconnected {
            detail: "Download cancelled by user.".into(),
        });
    }
    if let Some(parent) = part_path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|e| MobileError::Internal {
            detail: format!("Failed creating local download directory: {e}"),
        })?;
    }
    if let Ok(meta) = std::fs::symlink_metadata(part_path)
        && (meta.file_type().is_symlink() || !meta.is_file())
    {
        return Err(MobileError::invalid(
            "Refusing to write download into symlink or non-regular staging path.",
        ));
    }
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(accepted_offset == 0)
        .open(part_path)
        .map_err(|e| MobileError::Internal {
            detail: format!("Failed opening download staging file: {e}"),
        })?;
    let mut hasher = IncrementalSha256::new();
    if accepted_offset > 0 {
        file.set_len(accepted_offset)
            .map_err(|e| MobileError::Internal {
                detail: format!("Failed truncating download staging file to resume offset: {e}"),
            })?;
        file.seek(SeekFrom::Start(0))
            .map_err(|e| MobileError::Internal {
                detail: format!("Failed seeking download staging file: {e}"),
            })?;
        let mut buf = vec![0u8; FILE_CHUNK_SIZE];
        let mut remaining = accepted_offset;
        while remaining > 0 {
            if *cancel_rx.borrow() {
                return Err(MobileError::Disconnected {
                    detail: "Download cancelled by user.".into(),
                });
            }
            let want = (remaining as usize).min(buf.len());
            let n = file
                .read(&mut buf[..want])
                .map_err(|e| MobileError::Internal {
                    detail: format!("Failed seeding download resume SHA-256: {e}"),
                })?;
            if n == 0 {
                return Err(MobileError::Internal {
                    detail: "Download staging file truncated unexpectedly.".into(),
                });
            }
            hasher.update(&buf[..n]);
            remaining -= n as u64;
        }
        file.seek(SeekFrom::Start(accepted_offset))
            .map_err(|e| MobileError::Internal {
                detail: format!("Failed seeking download staging file to resume offset: {e}"),
            })?;
    }
    Ok((file, hasher))
}

fn write_and_hash_file_chunk(
    state: &Arc<Mutex<(std::fs::File, IncrementalSha256)>>,
    data: &[u8],
) -> Result<(), MobileError> {
    let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
    guard.1.update(data);
    guard.0.write_all(data).map_err(|e| MobileError::Internal {
        detail: format!("Failed writing download chunk: {e}"),
    })
}

async fn wait_for_transfer_accepted(
    wire_rx: &mut mpsc::Receiver<FileTransferWireMessage>,
    cancel_rx: &mut watch::Receiver<bool>,
    handle: &DirectNativeHandle,
    tid: u64,
) -> Result<(u64, Option<String>), (bool, MobileError)> {
    loop {
        let next = tokio::select! {
            biased;
            _ = cancel_rx.changed() => {
                let _ = handle.send_file_transfer_cancel(tid, Some("Cancelled by user.".into()));
                return Err((true, MobileError::Disconnected {
                    detail: "Upload cancelled by user.".into(),
                }));
            }
            res = tokio::time::timeout(TRANSFER_ACCEPT_TIMEOUT, wire_rx.recv()) => res,
        };
        match next {
            Ok(Some(FileTransferWireMessage::Event(ev))) => match ev.phase {
                FileTransferPhase::Accepted => {
                    return Ok((ev.resume_offset.unwrap_or(0), ev.resume_prefix_sha256));
                }
                FileTransferPhase::Failed => {
                    return Err((
                        false,
                        MobileError::PermissionDenied {
                            detail: ev
                                .error
                                .unwrap_or_else(|| "Remote host refused upload.".into()),
                        },
                    ));
                }
                FileTransferPhase::Cancelled => {
                    return Err((
                        true,
                        MobileError::Disconnected {
                            detail: ev
                                .error
                                .unwrap_or_else(|| "Upload cancelled by remote host.".into()),
                        },
                    ));
                }
                _ => {}
            },
            Ok(Some(FileTransferWireMessage::Chunk(_))) => {}
            Ok(None) => {
                return Err((
                    false,
                    MobileError::disconnected("Connection closed before host accepted upload."),
                ));
            }
            Err(_) => {
                return Err((
                    false,
                    MobileError::Timeout {
                        detail: "Timed out waiting for host upload acceptance.".into(),
                    },
                ));
            }
        }
    }
}

async fn wait_for_download_accepted(
    wire_rx: &mut mpsc::Receiver<FileTransferWireMessage>,
    cancel_rx: &mut watch::Receiver<bool>,
    handle: &DirectNativeHandle,
    tid: u64,
) -> Result<(u64, u64), (bool, MobileError)> {
    loop {
        let next = tokio::select! {
            biased;
            _ = cancel_rx.changed() => {
                let _ = handle.send_file_transfer_cancel(tid, Some("Cancelled by user.".into()));
                return Err((true, MobileError::Disconnected {
                    detail: "Download cancelled by user.".into(),
                }));
            }
            res = tokio::time::timeout(TRANSFER_ACCEPT_TIMEOUT, wire_rx.recv()) => res,
        };
        match next {
            Ok(Some(FileTransferWireMessage::Event(ev))) => match ev.phase {
                FileTransferPhase::Accepted => {
                    return Ok((ev.total_bytes, ev.resume_offset.unwrap_or(0)));
                }
                FileTransferPhase::Failed => {
                    return Err((
                        false,
                        MobileError::PermissionDenied {
                            detail: ev
                                .error
                                .unwrap_or_else(|| "Remote host refused download.".into()),
                        },
                    ));
                }
                FileTransferPhase::Cancelled => {
                    return Err((
                        true,
                        MobileError::Disconnected {
                            detail: ev
                                .error
                                .unwrap_or_else(|| "Download cancelled by remote host.".into()),
                        },
                    ));
                }
                _ => {}
            },
            Ok(Some(FileTransferWireMessage::Chunk(_))) => {}
            Ok(None) => {
                return Err((
                    false,
                    MobileError::disconnected("Connection closed before host accepted download."),
                ));
            }
            Err(_) => {
                return Err((
                    false,
                    MobileError::Timeout {
                        detail: "Timed out waiting for host download acceptance.".into(),
                    },
                ));
            }
        }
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
    mut network_gen_rx: watch::Receiver<u64>,
) {
    let mut attempt: u32 = 0;
    let _ = network_gen_rx.borrow_and_update();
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
            // Restore user's preferred codec config and clear transient decode error / step-down
            // state on every fresh connection attempt so reconnects recover hardware video.
            let mut tracker = video_tracker.lock().unwrap_or_else(|e| e.into_inner());
            tracker.active_config = tracker.user_preferred_config.clone();
            tracker.active_codec = MobileActiveVideoCodec::Tiles;
            tracker.monitor_errors.clear();
            tracker.stepdown_grace = None;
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
            res = network_gen_rx.changed() => {
                if res.is_ok() {
                    let _ = *network_gen_rx.borrow_and_update();
                }
            }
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
    let audio_thread = spawn_audio_dispatch_thread(audio_rx, observer.clone());

    let (media_queue, media_thread) = MobileMediaQueue::spawn(observer.clone());

    let (cursor_tx, mut cursor_rx) = watch::channel(None);
    let cursor_slot = CursorSinkSlot::new(cursor_tx).scoped(active_conn_id.clone(), conn_id);
    let mut cursor_open = true;

    let (shell_tx, mut shell_rx) = broadcast::channel::<RemoteShellUpdate>(128);
    let shell_slot = ShellSinkSlot::new(shell_tx).scoped(active_conn_id.clone(), conn_id);
    let mut shell_open = true;

    let kf_handle_slot: Arc<Mutex<Option<Arc<DirectNativeHandle>>>> = Arc::new(Mutex::new(None));
    let external_video = if config.hardware_video_h264 || config.hardware_video_hevc {
        let mq = media_queue.clone();
        let kf_slot = kf_handle_slot.clone();
        let ordered_sink = ExternalMediaSinkSlot::new(Arc::new(move |item| {
            mq.push_external(item, &|| {
                if let Ok(guard) = kf_slot.lock()
                    && let Some(ref h) = *guard
                {
                    h.request_keyframe();
                }
            });
        }))
        .scoped(active_conn_id.clone(), conn_id);
        Some(ExternalVideoConfig {
            h264_capable: config.hardware_video_h264,
            hevc_capable: config.hardware_video_hevc,
            multi_monitor_video_capable: config.multi_monitor_video,
            raw_video_sink: RawVideoSinkSlot::new(),
            tile_overlay_sink: None,
            ordered_media_sink: Some(ordered_sink),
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
        Some(VideoCodecConfigPayload::from(tracker.active_config.clone()))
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

    let (raw_handle, mut ev_rx) = connect_direct_native_with_options(
        core_host,
        config.enable_audio,
        Some(audio_slot.clone()),
        Some(cursor_slot),
        None,
        Some(shell_slot),
        options,
    );
    let handle = Arc::new(raw_handle);
    {
        *kf_handle_slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(handle.clone());
    }
    {
        let mut guard = active_handle.lock().unwrap_or_else(|e| e.into_inner());
        *guard = Some(ActiveSessionHandle::Native(handle.clone()));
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
                        media_queue.push_rgba(MobileRgbaFrame {
                            monitor_index: 0,
                            width: frame.width,
                            height: frame.height,
                            seq: frame.seq,
                            rgba: frame.data.to_vec(),
                        });
                    }
                    DirectNativeEvent::MonitorFrame { monitor_index, frame } => {
                        media_queue.push_rgba(MobileRgbaFrame {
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
                            if tracker.active_codec != mapped.active_codec {
                                tracker.active_codec = mapped.active_codec;
                                tracker.monitor_errors.clear();
                                tracker.stepdown_grace = None;
                            }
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
                    // Deduplicated: `ShellSinkSlot` already delivers `RemoteShellUpdate::PolicyChanged`.
                    DirectNativeEvent::RemoteShellPolicy { .. } => {}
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

    let discard = *shutdown_rx.borrow();
    audio_slot.detach();
    media_queue.close(discard);
    if let Ok(mut slot) = kf_handle_slot.lock() {
        *slot = None;
    }
    handle.close();
    join_worker_thread(media_thread).await;
    join_worker_thread(audio_thread).await;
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
    let audio_thread = spawn_audio_dispatch_thread(audio_rx, observer.clone());
    let (media_queue, media_thread) = MobileMediaQueue::spawn(observer.clone());

    let (handle, mut ev_rx) =
        connect_direct_rdp_with_audio(core_host, config.enable_audio, Some(audio_slot.clone()));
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
                        media_queue.push_rgba(MobileRgbaFrame {
                            monitor_index: 0,
                            width: frame.width,
                            height: frame.height,
                            seq: frame.seq,
                            rgba: frame.data.to_vec(),
                        });
                    }
                    DirectRdpEvent::MonitorFrame { monitor_index, frame } => {
                        media_queue.push_rgba(MobileRgbaFrame {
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
        }
    }

    let discard = *shutdown_rx.borrow();
    audio_slot.detach();
    media_queue.close(discard);
    handle.close();
    join_worker_thread(media_thread).await;
    join_worker_thread(audio_thread).await;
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
    let (media_queue, media_thread) = MobileMediaQueue::spawn(observer.clone());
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
                        media_queue.push_rgba(MobileRgbaFrame {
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

    let discard = *shutdown_rx.borrow();
    media_queue.close(discard);
    handle.close();
    join_worker_thread(media_thread).await;
    AttemptOutcome {
        reached_ready,
        last_error,
    }
}

#[cfg(test)]
mod media_queue_tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use versyxdesk_core::desktop::direct_native::{DecodedTileOverlay, RawVideoFrame};
    use versyxdesk_core::desktop::native_proto::ActiveVideoCodec;

    struct RecordingObserver {
        events: Mutex<Vec<String>>,
        gate: Arc<(Mutex<bool>, Condvar)>,
    }

    impl MobileSessionObserver for RecordingObserver {
        fn on_state_changed(&self, _: MobileSessionState) {}
        fn on_ready(&self, _: MobileSessionCapabilities) {}
        fn on_video_frame(&self, frame: MobileVideoFrame) {
            let (l, c) = &*self.gate;
            let mut open = l.lock().unwrap();
            while !*open {
                open = c.wait(open).unwrap();
            }
            drop(open);
            self.events
                .lock()
                .unwrap()
                .push(format!("v:{}:{}", frame.seq, frame.is_keyframe));
        }
        fn on_tile_overlay(&self, overlay: MobileTileOverlay) {
            let (l, c) = &*self.gate;
            let mut open = l.lock().unwrap();
            while !*open {
                open = c.wait(open).unwrap();
            }
            drop(open);
            self.events
                .lock()
                .unwrap()
                .push(format!("t:{}:{}", overlay.seq, overlay.is_full_frame));
        }
        fn on_rgba_frame(&self, frame: MobileRgbaFrame) {
            self.events
                .lock()
                .unwrap()
                .push(format!("r:{}", frame.seq));
        }
        fn on_cursor_shape(&self, _: MobileCursorShape) {}
        fn on_audio_packet(&self, _: MobileAudioPacket) {}
        fn on_audio_status(&self, _: MobileAudioStatus) {}
        fn on_monitors_changed(&self, _: Vec<MobileMonitorInfo>, _: u32, _: u32, _: u32) {}
        fn on_clipboard_text(&self, _: String) {}
        fn on_clipboard_image(&self, _: Vec<u8>, _: u32, _: u32) {}
        fn on_telemetry(&self, _: MobileTelemetry) {}
        fn on_video_codec_status(&self, _: MobileVideoCodecStatus) {}
        fn on_gamepad_status(&self, _: MobileGamepadStatus) {}
        fn on_privacy_curtain_status(&self, _: MobilePrivacyCurtainStatus) {}
        fn on_annotation_status(&self, _: MobileAnnotationStatus) {}
        fn on_support_chat(&self, _: MobileSupportChatMessage) {}
        fn on_shell_event(&self, _: MobileShellEvent) {}
        fn on_file_transfer_ack(&self, _: MobileFileTransferAck) {}
        fn on_display_mode_update(&self, _: MobileDisplayModeResponse) {}
        fn on_error(&self, _: String) {}
    }

    #[test]
    fn mobile_media_queue_preserves_wire_order_and_enforces_hard_cap() {
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        let obs = Arc::new(RecordingObserver {
            events: Mutex::new(Vec::new()),
            gate: gate.clone(),
        });
        let (q, thread) = MobileMediaQueue::spawn(obs.clone());
        let kf_reqs = Arc::new(AtomicUsize::new(0));
        let kf_cb = {
            let c = kf_reqs.clone();
            move || {
                c.fetch_add(1, Ordering::Relaxed);
            }
        };

        // Push wire-ordered video -> tile -> video while consumer is gated.
        let mk_v = |seq: u64, is_kf: bool| {
            ExternalMediaFrame::Video(RawVideoFrame {
                monitor_index: 0,
                codec: ActiveVideoCodec::H264,
                width: 64,
                height: 48,
                seq,
                is_keyframe: is_kf,
                bitrate_kbps: 1000,
                annex_b: vec![0, 0, 0, 1, 0x65],
            })
        };
        let mk_t = |seq: u64, full: bool| {
            ExternalMediaFrame::TileOverlay(DecodedTileOverlay {
                monitor_index: 0,
                frame_width: 64,
                frame_height: 48,
                seq,
                is_full_frame: full,
                moves: vec![],
                tiles: vec![],
            })
        };

        q.push_external(mk_v(1, true), &kf_cb);
        q.push_external(mk_t(2, false), &kf_cb);
        q.push_external(mk_v(3, false), &kf_cb);

        // Open gate and drain cleanly.
        {
            let (l, c) = &*gate;
            *l.lock().unwrap() = true;
            c.notify_all();
        }
        q.close(false);
        if let Some(h) = thread {
            let _ = h.join();
        }
        let delivered = obs.events.lock().unwrap().clone();
        assert_eq!(delivered, vec!["v:1:true", "t:2:false", "v:3:false"]);

        // Now verify MEDIA_QUEUE_HARD_MAX_ITEMS cap across partial tile & keyframe bursts.
        let gate2 = Arc::new((Mutex::new(false), Condvar::new()));
        let obs2 = Arc::new(RecordingObserver {
            events: Mutex::new(Vec::new()),
            gate: gate2.clone(),
        });
        let (q2, thread2) = MobileMediaQueue::spawn(obs2.clone());
        // First item gets popped by worker and blocks on gate2; push > 256 partial tiles.
        q2.push_external(mk_v(1, true), &kf_cb);
        for i in 2..=(MEDIA_QUEUE_HARD_MAX_ITEMS as u64 + 20) {
            q2.push_external(mk_t(i, false), &kf_cb);
        }
        assert!(
            kf_reqs.load(Ordering::Relaxed) >= 1,
            "hard-cap partial tile overflow must request a fresh keyframe"
        );
        // Keyframe clears awaiting_idr and stays strictly bounded.
        for i in 1..=(MEDIA_QUEUE_HARD_MAX_ITEMS as u64 + 10) {
            q2.push_external(mk_v(1000 + i, true), &kf_cb);
        }
        {
            let (l, _) = &*q2.inner;
            assert!(l.lock().unwrap().queue.len() <= MEDIA_QUEUE_HARD_MAX_ITEMS);
        }
        {
            let (l, c) = &*gate2;
            *l.lock().unwrap() = true;
            c.notify_all();
        }
        q2.close(true);
        if let Some(h) = thread2 {
            let _ = h.join();
        }
    }
}
