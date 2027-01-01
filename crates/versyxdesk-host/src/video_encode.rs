//! Host-side Windows Media Foundation hardware/OS-fallback video encoder (H.264 & HW-only HEVC),
//! Adaptive Bitrate (ABR) controller, and Lossless LZ4 Text Refinement tracker.
//!
//! Fallback chain: `HEVC (HW) → H.264 (HW) → H.264 (OS SW) → LZ4/JPEG Tiles`.
//! Zero third-party DLLs, zero idle CPU overhead, zero B-frames for ultra-low interactive latency.

use std::time::{Duration, Instant};
use versyxdesk_core::desktop::native_proto::{
    ActiveVideoCodec, MAX_SUBSCRIBED_MONITORS, VIDEO_CELLULAR_MIN_BITRATE_KBPS,
    VIDEO_DEFAULT_AUTO_MAX_BITRATE_KBPS, VIDEO_MAX_BITRATE_KBPS, VIDEO_MIN_BITRATE_KBPS,
    VIDEO_MIN_FPS_CAP, VideoCodecConfigPayload, VideoCodecStatusPayload,
};
#[cfg(any(test, not(target_os = "windows")))]
use versyxdesk_core::desktop::native_proto::VIDEO_MIN_KEYFRAME_INTERVAL_SECS;
use versyxdesk_core::desktop::video_codec::{
    HostVideoCapabilities, VideoEncoderCandidate, negotiate_video_codec_plan,
};
#[cfg(target_os = "windows")]
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D};
#[cfg(target_os = "windows")]
use windows::core::Interface;

/// Motion-idle debounce window before emitting a 100% lossless LZ4 RGB444 text polish frame.
/// Kept above natural typing/scrolling pause cadence so brief pauses don't strobe 4:2:0 ↔ 4:4:4.
pub const LOSSLESS_REFINEMENT_DEBOUNCE: Duration = Duration::from_millis(750);

/// Longer motion-idle debounce used when a mobile/cellular client enables `low_bandwidth_profile`
/// so brief touch-scroll pauses don't trigger large lossless LZ4 full-screen bursts over 4G/5G.
pub const LOSSLESS_REFINEMENT_DEBOUNCE_CELLULAR: Duration = Duration::from_millis(1_500);

/// Interval between Adaptive Bitrate (ABR) target evaluations.
pub const ABR_EVAL_INTERVAL: Duration = Duration::from_millis(500);

/// Minimum spacing between consecutive congestion-drop multiplicative backoffs so a brief
/// 300–500 ms Wi-Fi hiccup cannot collapse 15 Mbps straight down to the 1.5 Mbps floor.
pub const ABR_DROP_BACKOFF_MIN_INTERVAL: Duration = Duration::from_millis(250);

/// Bounded non-blocking wait for an async GPU MFT (`METransformNeedInput`) before treating the
/// pipeline as stalled (high enough to ride out brief GPU/driver spikes without freezing capture).
pub const ASYNC_MFT_NEED_INPUT_TIMEOUT: Duration = Duration::from_millis(200);

/// Maximum in-place resets of the active hardware encoder candidate before stepping down the
/// fallback chain (`HEVC HW → H.264 HW → H.264 SW → Tiles`).
const MAX_TRANSIENT_HW_RETRIES: u8 = 1;

/// Sustained healthy encode duration after which transient hardware retry credits reset.
const TRANSIENT_HW_HEALTHY_WINDOW: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RuntimeFallbackAction {
    RetrySameCandidate,
    StepDown,
}

/// Snapshot of live QUIC transport congestion signals sampled by the host Media lane writer
/// and consumed by [`HostVideoSession::tick_abr_with_quic`] so ABR backs off immediately on
/// queuing delay (`rtt - min_rtt`), packet loss, congestion events, or BDP ceiling drops rather
/// than waiting for a 4 MiB QUIC send window to fill up.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct QuicPathAbrObservation {
    pub rtt_ms: u32,
    pub min_rtt_ms: u32,
    pub lost_packets_delta: u64,
    pub congestion_events_delta: u64,
    pub bdp_ceiling_kbps: Option<u32>,
}

/// Pure-Rust Adaptive Bitrate controller responding smoothly to flush/network RTT EWMA and
/// outbound queue drops without recreating the active Media Foundation encoder.
#[derive(Debug, Clone)]
pub struct AbrController {
    current_kbps: u32,
    min_kbps: u32,
    low_bandwidth_profile: bool,
    ewma_latency_ms: f32,
    last_eval_at: Option<Instant>,
    last_drop_backoff_at: Option<Instant>,
}

impl AbrController {
    pub fn new(initial_ceiling_kbps: u32) -> Self {
        Self::new_with_bounds(VIDEO_MIN_BITRATE_KBPS, initial_ceiling_kbps, false)
    }

    pub fn new_with_bounds(
        min_kbps: u32,
        initial_ceiling_kbps: u32,
        low_bandwidth_profile: bool,
    ) -> Self {
        let floor = min_kbps.clamp(VIDEO_CELLULAR_MIN_BITRATE_KBPS, VIDEO_MAX_BITRATE_KBPS);
        let ceiling = clamp_ceiling_with_floor(initial_ceiling_kbps, floor);
        // Desktop starts conservative (~70% of ceiling); cellular/low-bandwidth starts even
        // gentler (~55% of ceiling) so initial mobile WAN IDR frames never saturate 4G/5G links.
        let initial_pct = if low_bandwidth_profile { 55 } else { 70 };
        let initial = ((ceiling as u64 * initial_pct) / 100) as u32;
        let initial = initial.clamp(floor, ceiling);
        Self {
            current_kbps: initial,
            min_kbps: floor,
            low_bandwidth_profile,
            ewma_latency_ms: 15.0,
            last_eval_at: None,
            last_drop_backoff_at: None,
        }
    }

    pub fn current_kbps(&self) -> u32 {
        self.current_kbps
    }

    #[cfg(test)]
    pub fn min_kbps(&self) -> u32 {
        self.min_kbps
    }

    /// Updates the configured ceiling without injecting a synthetic latency sample into the live
    /// EWMA. Clamps immediately if lowered; resets the evaluation timer if raised so ramp-up can
    /// begin on the next real network observation.
    #[cfg(test)]
    pub fn apply_ceiling(&mut self, ceiling_kbps: u32) -> Option<u32> {
        self.apply_bounds(self.min_kbps, ceiling_kbps, self.low_bandwidth_profile)
    }

    /// Updates floor, ceiling, and low-bandwidth profile together without corrupting live EWMA.
    pub fn apply_bounds(
        &mut self,
        min_kbps: u32,
        ceiling_kbps: u32,
        low_bandwidth_profile: bool,
    ) -> Option<u32> {
        let floor = min_kbps.clamp(VIDEO_CELLULAR_MIN_BITRATE_KBPS, VIDEO_MAX_BITRATE_KBPS);
        let ceiling = clamp_ceiling_with_floor(ceiling_kbps, floor);
        let entered_low_bw = low_bandwidth_profile && !self.low_bandwidth_profile;
        self.min_kbps = floor;
        self.low_bandwidth_profile = low_bandwidth_profile;

        let mut target = self.current_kbps.clamp(floor, ceiling);
        if entered_low_bw {
            let gentle = (((ceiling as u64) * 55) / 100) as u32;
            target = target.min(gentle.clamp(floor, ceiling));
        }
        if target != self.current_kbps {
            self.current_kbps = target;
            self.last_eval_at = None;
            return Some(target);
        }
        self.last_eval_at = None;
        None
    }

    /// Evaluates congestion signals. Returns `Some(new_kbps)` when the encoder bitrate should be
    /// updated dynamically via `CODECAPI_AVEncCommonMeanBitRate`.
    pub fn evaluate(
        &mut self,
        now: Instant,
        latency_ms: u32,
        dropped_frames: u32,
        ceiling_kbps: u32,
    ) -> Option<u32> {
        let floor = self.min_kbps;
        let ceiling = clamp_ceiling_with_floor(ceiling_kbps, floor);
        // Immediate clamp if user lowered the ceiling or raised the floor.
        if self.current_kbps > ceiling || self.current_kbps < floor {
            self.current_kbps = self.current_kbps.clamp(floor, ceiling);
            self.last_eval_at = Some(now);
            return Some(self.current_kbps);
        }

        if dropped_frames > 0 {
            if let Some(prev_drop) = self.last_drop_backoff_at
                && now.saturating_duration_since(prev_drop) < ABR_DROP_BACKOFF_MIN_INTERVAL
            {
                return None;
            }
            self.last_drop_backoff_at = Some(now);
        } else if let Some(prev) = self.last_eval_at
            && now.saturating_duration_since(prev) < ABR_EVAL_INTERVAL
        {
            return None;
        }
        self.last_eval_at = Some(now);

        let sample = (latency_ms as f32).min(2_000.0);
        self.ewma_latency_ms = self.ewma_latency_ms * 0.75 + sample * 0.25;

        let in_cellular_range = self.current_kbps < VIDEO_MIN_BITRATE_KBPS;
        let next = if dropped_frames > 0 || self.ewma_latency_ms >= 120.0 {
            // Multiplicative backoff on congestion / queue drops.
            ((self.current_kbps as u64 * 72) / 100) as u32
        } else if self.ewma_latency_ms >= 60.0 {
            ((self.current_kbps as u64 * 85) / 100) as u32
        } else if self.ewma_latency_ms <= 35.0 {
            // Smooth additive increase when network is healthy (finer 100 kbps steps below 1.5 Mbps
            // for cellular links, unchanged 500 kbps steps on desktop).
            let step = if in_cellular_range {
                (self.current_kbps / 10).max(100)
            } else {
                (self.current_kbps / 12).max(500)
            };
            self.current_kbps.saturating_add(step)
        } else {
            self.current_kbps
        }
        .clamp(floor, ceiling);

        let delta_threshold = if in_cellular_range || next < VIDEO_MIN_BITRATE_KBPS {
            100
        } else {
            250
        };
        if next.abs_diff(self.current_kbps) >= delta_threshold
            || (next == ceiling && self.current_kbps != ceiling)
            || (next == floor && self.current_kbps != floor)
        {
            self.current_kbps = next;
            Some(next)
        } else {
            None
        }
    }
}

fn clamp_ceiling_with_floor(raw: u32, floor: u32) -> u32 {
    if raw == 0 {
        VIDEO_DEFAULT_AUTO_MAX_BITRATE_KBPS.max(floor)
    } else {
        raw.clamp(floor, VIDEO_MAX_BITRATE_KBPS)
    }
}

/// Pure-Rust debounce tracker that schedules exactly one lossless LZ4 RGB444 refresh ~750 ms
/// after motion pauses in H.264/HEVC mode, keeping code & UI text 100% pixel-exact while emitting
/// zero idle traffic once refined.
#[derive(Debug, Default, Clone)]
pub struct LosslessRefinementTracker {
    last_motion_at: Option<Instant>,
    pending_polish: bool,
}

impl LosslessRefinementTracker {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn on_video_frame_sent(&mut self, now: Instant) {
        self.last_motion_at = Some(now);
        self.pending_polish = true;
    }

    #[cfg(test)]
    pub fn should_emit_polish(&self, now: Instant, enabled: bool) -> bool {
        self.should_emit_polish_with_debounce(now, enabled, LOSSLESS_REFINEMENT_DEBOUNCE)
    }

    pub fn should_emit_polish_with_debounce(
        &self,
        now: Instant,
        enabled: bool,
        debounce: Duration,
    ) -> bool {
        if !enabled || !self.pending_polish {
            return false;
        }
        let Some(last) = self.last_motion_at else {
            return false;
        };
        now.saturating_duration_since(last) >= debounce
    }

    pub fn on_polish_sent(&mut self) {
        self.pending_polish = false;
    }

    pub fn reset(&mut self) {
        self.last_motion_at = None;
        self.pending_polish = false;
    }
}

/// Encoded H.264 or HEVC Annex-B access unit emitted by [`MfVideoEncoder`].
#[derive(Debug, Clone)]
pub struct EncodedVideoUnit {
    pub data: Vec<u8>,
    pub is_keyframe: bool,
}

/// Low-latency Windows Media Foundation H.264 / HW-HEVC encoder.
pub struct MfVideoEncoder {
    #[cfg(target_os = "windows")]
    inner: win_mf_enc::WinMfVideoEncoder,
    #[cfg(not(target_os = "windows"))]
    _dummy: (),
}

impl MfVideoEncoder {
    #[cfg(any(test, not(target_os = "windows")))]
    pub fn new(
        candidate: VideoEncoderCandidate,
        width: u32,
        height: u32,
        fps: u32,
        bitrate_kbps: u32,
    ) -> Result<Self, String> {
        #[cfg(target_os = "windows")]
        {
            Self::new_with_d3d11(
                candidate,
                width,
                height,
                fps,
                bitrate_kbps,
                VIDEO_MIN_KEYFRAME_INTERVAL_SECS,
                None,
            )
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (candidate, width, height, fps, bitrate_kbps);
            Err("Media Foundation encoder is only supported on Windows".into())
        }
    }

    #[cfg(target_os = "windows")]
    pub fn new_with_d3d11(
        candidate: VideoEncoderCandidate,
        width: u32,
        height: u32,
        fps: u32,
        bitrate_kbps: u32,
        gop_secs: u32,
        d3d11_device: Option<(ID3D11Device, ID3D11DeviceContext)>,
    ) -> Result<Self, String> {
        if candidate == VideoEncoderCandidate::Tiles {
            return Err("Tiles does not use MfVideoEncoder".into());
        }
        let inner = win_mf_enc::WinMfVideoEncoder::new(
            candidate,
            width,
            height,
            fps,
            bitrate_kbps,
            gop_secs,
            d3d11_device,
        )?;
        Ok(Self { inner })
    }

    pub fn is_zero_copy_gpu(&self) -> bool {
        #[cfg(target_os = "windows")]
        {
            self.inner.zero_copy_gpu
        }
        #[cfg(not(target_os = "windows"))]
        {
            false
        }
    }

    #[cfg(target_os = "windows")]
    pub fn d3d11_device_key(&self) -> Option<usize> {
        self.inner.d3d11_device_key
    }

    #[cfg(target_os = "windows")]
    pub fn encode_d3d11_texture(
        &mut self,
        src_tex: &ID3D11Texture2D,
        width: u32,
        height: u32,
        force_keyframe: bool,
    ) -> Result<Vec<EncodedVideoUnit>, String> {
        self.inner
            .encode_d3d11_texture(src_tex, width, height, force_keyframe)
    }

    pub fn encoder_name(&self) -> &str {
        #[cfg(target_os = "windows")]
        {
            &self.inner.encoder_name
        }
        #[cfg(not(target_os = "windows"))]
        {
            ""
        }
    }

    pub fn dimensions(&self) -> (u32, u32) {
        #[cfg(target_os = "windows")]
        {
            (self.inner.display_w, self.inner.display_h)
        }
        #[cfg(not(target_os = "windows"))]
        {
            (0, 0)
        }
    }

    pub fn set_bitrate_kbps(&mut self, bitrate_kbps: u32) {
        #[cfg(target_os = "windows")]
        {
            self.inner.set_bitrate_kbps(bitrate_kbps);
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = bitrate_kbps;
        }
    }

    pub fn set_pacing_and_bitrate(&mut self, bitrate_kbps: u32, effective_fps: u32, gop_secs: u32) {
        #[cfg(target_os = "windows")]
        {
            self.inner
                .set_pacing_and_bitrate(bitrate_kbps, effective_fps, gop_secs);
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (bitrate_kbps, effective_fps, gop_secs);
        }
    }

    pub fn encode_bgra(
        &mut self,
        bgra: &[u8],
        row_pitch: usize,
        width: u32,
        height: u32,
        force_keyframe: bool,
    ) -> Result<Vec<EncodedVideoUnit>, String> {
        #[cfg(target_os = "windows")]
        {
            self.inner
                .encode_bgra(bgra, row_pitch, width, height, force_keyframe)
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (bgra, row_pitch, width, height, force_keyframe);
            Err("Media Foundation encoder unavailable".into())
        }
    }

    /// Non-blocking drain of any pending async MFT outputs that completed after the previous
    /// `encode_bgra` call returned (e.g., cold-start GPU IDR or final resting frame on idle).
    pub fn drain_pending_outputs(&mut self) -> Result<Vec<EncodedVideoUnit>, String> {
        #[cfg(target_os = "windows")]
        {
            self.inner.drain_pending_outputs()
        }
        #[cfg(not(target_os = "windows"))]
        {
            Ok(Vec::new())
        }
    }
}

/// Manages one per-client adaptive video streaming session on the capture thread, including
/// automatic fallback `HEVC HW → H.264 HW → H.264 SW → Tiles`, dynamic ABR, and lossless polish.
pub struct HostVideoSession {
    host_caps: HostVideoCapabilities,
    client_h264_capable: bool,
    client_hevc_capable: bool,
    config: VideoCodecConfigPayload,
    plan: Vec<VideoEncoderCandidate>,
    plan_idx: usize,
    encoder: Option<MfVideoEncoder>,
    abr: AbrController,
    pub lossless_tracker: LosslessRefinementTracker,
    fps: u32,
    effective_fps_tier: u32,
    hdr_active: bool,
    active_video_monitors: u32,
    pending_keyframe: bool,
    status_dirty: bool,
    last_fallback_note: Option<String>,
    transient_hw_retries: u8,
    healthy_encode_since: Option<Instant>,
    runtime_fallback_active: bool,
}

impl HostVideoSession {
    pub fn new(
        host_caps: HostVideoCapabilities,
        client_h264_capable: bool,
        client_hevc_capable: bool,
        fps: u32,
    ) -> Self {
        let config = VideoCodecConfigPayload::default();
        let plan = negotiate_video_codec_plan(
            config.mode,
            &host_caps,
            client_h264_capable,
            client_hevc_capable,
        );
        let abr = AbrController::new(config.effective_max_bitrate_kbps());
        let clamped_fps = fps.clamp(5, 120);
        let video_active = plan
            .first()
            .copied()
            .unwrap_or(VideoEncoderCandidate::Tiles)
            != VideoEncoderCandidate::Tiles;
        let initial_monitors = u32::from(video_active);
        Self {
            host_caps,
            client_h264_capable,
            client_hevc_capable,
            config,
            plan,
            plan_idx: 0,
            encoder: None,
            abr,
            lossless_tracker: LosslessRefinementTracker::new(),
            fps: clamped_fps,
            effective_fps_tier: clamped_fps,
            hdr_active: false,
            active_video_monitors: initial_monitors,
            pending_keyframe: video_active,
            status_dirty: true,
            last_fallback_note: None,
            transient_hw_retries: 0,
            healthy_encode_since: None,
            runtime_fallback_active: false,
        }
    }

    pub fn set_hdr_active(&mut self, active: bool) {
        if self.hdr_active != active {
            self.hdr_active = active;
            self.status_dirty = true;
        }
    }

    pub fn set_active_video_monitors(&mut self, count: u32) {
        let clamped = if self.is_video_active() {
            count.clamp(1, MAX_SUBSCRIBED_MONITORS as u32)
        } else {
            0
        };
        if self.active_video_monitors != clamped {
            self.active_video_monitors = clamped;
            self.status_dirty = true;
        }
    }

    pub fn is_zero_copy_gpu(&self) -> bool {
        self.encoder.as_ref().is_some_and(|e| e.is_zero_copy_gpu())
    }

    /// True when the session should attempt the zero-copy GPU capture path (either an active
    /// zero-copy GPU encoder is already running, or no encoder is initialized yet and the next
    /// candidate is a hardware GPU MFT).
    pub fn prefers_zero_copy_gpu(&self, has_d3d11_video_device: bool) -> bool {
        if !has_d3d11_video_device {
            return false;
        }
        match self.encoder.as_ref() {
            Some(enc) => enc.is_zero_copy_gpu(),
            None => self.current_candidate().is_hardware(),
        }
    }

    pub fn hdr_tone_map(&self) -> versyxdesk_core::desktop::hdr::HdrToneMapOperator {
        self.config.hdr_tone_map
    }

    pub fn client_supports_video(&self) -> bool {
        (self.host_caps.h264_supported() && self.client_h264_capable)
            || (self.host_caps.hevc_supported() && self.client_hevc_capable)
    }

    pub fn current_candidate(&self) -> VideoEncoderCandidate {
        self.plan
            .get(self.plan_idx)
            .copied()
            .unwrap_or(VideoEncoderCandidate::Tiles)
    }

    pub fn is_video_active(&self) -> bool {
        self.current_candidate() != VideoEncoderCandidate::Tiles
    }

    /// Returns `true` only when video streaming is active and a deferred IDR keyframe has not yet
    /// been submitted to the encoder. Never returns `true` in `Tiles` mode (where `encode_*` does
    /// not run and cannot consume `pending_keyframe`).
    pub fn has_pending_keyframe(&self) -> bool {
        self.is_video_active() && self.pending_keyframe
    }

    /// Unconditionally consumes any latched `pending_keyframe` flag and merges it with an explicit
    /// caller `force_keyframe` request. Never uses short-circuit `force_keyframe || take(...)`,
    /// which would leave `pending_keyframe` latched `true` forever when callers pass
    /// `force_kf = keyframe_flag || session.has_pending_keyframe()`.
    #[inline]
    fn consume_pending_keyframe(&mut self, force_keyframe: bool) -> bool {
        let had_pending = std::mem::take(&mut self.pending_keyframe);
        force_keyframe || had_pending
    }

    pub fn lossless_text_refinement_enabled(&self) -> bool {
        self.config.lossless_text_refinement
    }

    pub fn lossless_refinement_debounce(&self) -> Duration {
        if self.config.low_bandwidth_profile {
            LOSSLESS_REFINEMENT_DEBOUNCE_CELLULAR
        } else {
            LOSSLESS_REFINEMENT_DEBOUNCE
        }
    }

    /// Session FPS ceiling used to negotiate Media Foundation `MF_MT_FRAME_RATE` so cellular
    /// upward recovery (`15 -> 24 -> 30/60 FPS`) never exceeds the negotiated stream frame rate
    /// or H.264/HEVC Level budget.
    pub fn fps_ceiling(&self) -> u32 {
        if self.config.max_fps > 0 {
            self.fps.min(self.config.max_fps.max(VIDEO_MIN_FPS_CAP))
        } else {
            self.fps
        }
    }

    /// Computes the active capture target FPS honoring optional mobile `max_fps` caps and
    /// cellular `low_bandwidth_profile` hysteresis tiering (`+150 kbps` upward hysteresis).
    ///
    /// Returns `self.fps` completely unchanged for default desktop sessions (`!low_bandwidth_profile`
    /// and `max_fps == 0`).
    pub fn effective_target_fps(&mut self) -> u32 {
        if !self.config.low_bandwidth_profile && self.config.max_fps == 0 {
            self.effective_fps_tier = self.fps;
            return self.fps;
        }
        let ceiling = self.fps_ceiling();
        let next = if !self.config.low_bandwidth_profile {
            ceiling
        } else {
            compute_cellular_fps_tier(self.abr.current_kbps(), self.effective_fps_tier, ceiling)
        };
        if next != self.effective_fps_tier {
            self.effective_fps_tier = next;
            self.status_dirty = true;
        }
        next
    }

    pub fn target_bitrate_kbps(&self) -> u32 {
        if self.is_video_active() {
            self.abr.current_kbps()
        } else {
            0
        }
    }

    pub fn is_low_bandwidth_profile(&self) -> bool {
        self.config.low_bandwidth_profile
    }

    /// Applies a new client `0x34 VideoCodecConfig`. Returns `true` if the active codec or
    /// geometry needs a fresh keyframe.
    pub fn reconfigure(&mut self, cfg: VideoCodecConfigPayload) -> bool {
        let clean = cfg.sanitized();
        let mode_changed = clean.mode != self.config.mode;
        let max_fps_changed = clean.max_fps != self.config.max_fps;
        let bounds_changed = clean.max_bitrate_kbps != self.config.max_bitrate_kbps
            || clean.min_bitrate_kbps != self.config.min_bitrate_kbps
            || clean.low_bandwidth_profile != self.config.low_bandwidth_profile;
        let prev_gop = self.config.effective_keyframe_interval_secs();
        let next_gop = clean.effective_keyframe_interval_secs();
        let gop_changed = prev_gop != next_gop;
        let fps_cap_changed =
            max_fps_changed || clean.low_bandwidth_profile != self.config.low_bandwidth_profile;
        self.config = clean;
        self.status_dirty = true;
        // Always update ABR bounds BEFORE checking `mode_changed` so simultaneous mode + ceiling
        // changes immediately initialize the new encoder & status within the requested bitrate cap.
        let updated_kbps = if bounds_changed {
            self.abr.apply_bounds(
                self.config.effective_min_bitrate_kbps(),
                self.config.effective_max_bitrate_kbps(),
                self.config.low_bandwidth_profile,
            )
        } else {
            None
        };
        let eff_fps = if fps_cap_changed || bounds_changed {
            self.effective_target_fps()
        } else {
            self.effective_fps_tier
        };
        if mode_changed {
            self.encoder = None;
            self.lossless_tracker.reset();
            self.last_fallback_note = None;
            self.transient_hw_retries = 0;
            self.healthy_encode_since = None;
            self.runtime_fallback_active = false;
            self.plan = negotiate_video_codec_plan(
                self.config.mode,
                &self.host_caps,
                self.client_h264_capable,
                self.client_hevc_capable,
            );
            self.plan_idx = 0;
            self.pending_keyframe = self.is_video_active();
            return true;
        }
        // Re-initialize the MF encoder cleanly when explicit `max_fps` changes so `MF_MT_FRAME_RATE`
        // matches the client's ceiling (never runs on desktop default `max_fps == 0`).
        if max_fps_changed && self.is_video_active() {
            self.encoder = None;
            self.lossless_tracker.reset();
            self.pending_keyframe = true;
            return true;
        }
        if (updated_kbps.is_some() || gop_changed || fps_cap_changed)
            && let Some(ref mut enc) = self.encoder
        {
            enc.set_pacing_and_bitrate(self.abr.current_kbps(), eff_fps, next_gop);
        }
        false
    }

    #[cfg(test)]
    pub fn tick_abr(&mut self, now: Instant, latency_ms: u32, dropped_frames: u32) {
        self.tick_abr_with_quic(now, latency_ms, dropped_frames, None);
    }

    pub fn tick_abr_with_quic(
        &mut self,
        now: Instant,
        latency_ms: u32,
        dropped_frames: u32,
        quic: Option<QuicPathAbrObservation>,
    ) {
        if !self.is_video_active() {
            return;
        }
        let config_ceiling = self.config.effective_max_bitrate_kbps();
        let floor = self.config.effective_min_bitrate_kbps();
        let (eff_latency_ms, eff_drops, eff_ceiling) = if let Some(q) = quic {
            let queue_delay_ms = q.rtt_ms.saturating_sub(q.min_rtt_ms);
            // Weight queuing delay 2× so 30 ms of RTT bloat gently holds/backs off and 60+ ms
            // backs off before router/cellular buffers build multi-hundred-ms latency.
            let lat = latency_ms.max(queue_delay_ms.saturating_mul(2));
            let drops = if q.congestion_events_delta > 0 || q.lost_packets_delta >= 3 {
                dropped_frames.max(1)
            } else {
                dropped_frames
            };
            let ceil = match q.bdp_ceiling_kbps {
                // Allow 25% probe headroom above instantaneous cwnd/RTT BDP so BBR can ramp up,
                // while preventing the encoder from stuffing far above path capacity.
                Some(bdp) if bdp >= floor => config_ceiling.min(bdp.saturating_mul(5) / 4),
                _ => config_ceiling,
            };
            (lat, drops, ceil)
        } else {
            (latency_ms, dropped_frames, config_ceiling)
        };

        if let Some(new_kbps) = self.abr.evaluate(now, eff_latency_ms, eff_drops, eff_ceiling) {
            let eff_fps = if self.config.low_bandwidth_profile {
                self.effective_target_fps()
            } else {
                self.effective_fps_tier
            };
            let gop_secs = self.config.effective_keyframe_interval_secs();
            if let Some(ref mut enc) = self.encoder {
                if self.config.low_bandwidth_profile || self.config.max_fps > 0 {
                    enc.set_pacing_and_bitrate(new_kbps, eff_fps, gop_secs);
                } else {
                    enc.set_bitrate_kbps(new_kbps);
                }
            }
            self.status_dirty = true;
        }
    }

    /// Drops the current encoder (e.g. on monitor switch or desktop switch) so the next frame
    /// initializes cleanly at the new resolution with an IDR keyframe. If the session previously
    /// stepped down only because of a transient runtime stall (not an init failure), restore the
    /// preferred primary candidate so hardware/zero-copy encoding recovers automatically.
    pub fn reset_encoder(&mut self) {
        self.encoder = None;
        self.lossless_tracker.reset();
        self.transient_hw_retries = 0;
        self.healthy_encode_since = None;
        if self.runtime_fallback_active && self.plan_idx > 0 {
            self.plan_idx = 0;
            self.runtime_fallback_active = false;
            self.status_dirty = true;
        }
        self.pending_keyframe = self.is_video_active();
    }

    fn record_encode_success(&mut self, now: Instant) {
        match self.healthy_encode_since {
            Some(since) => {
                if self.transient_hw_retries > 0
                    && now.saturating_duration_since(since) >= TRANSIENT_HW_HEALTHY_WINDOW
                {
                    self.transient_hw_retries = 0;
                }
            }
            None => {
                self.healthy_encode_since = Some(now);
            }
        }
    }

    /// Evaluates whether a runtime hardware encode failure should first attempt a clean in-place
    /// reset of the current candidate or immediately step down the fallback chain.
    fn record_runtime_encode_failure(&mut self, note: String) -> RuntimeFallbackAction {
        self.encoder = None;
        self.lossless_tracker.reset();
        self.pending_keyframe = true;
        self.healthy_encode_since = None;
        if self.current_candidate().is_hardware()
            && self.transient_hw_retries < MAX_TRANSIENT_HW_RETRIES
        {
            self.transient_hw_retries = self.transient_hw_retries.saturating_add(1);
            return RuntimeFallbackAction::RetrySameCandidate;
        }
        self.transient_hw_retries = 0;
        self.runtime_fallback_active = true;
        self.step_down_fallback(note);
        RuntimeFallbackAction::StepDown
    }

    /// Non-blocking poll for any delayed async GPU MFT frames that became ready while the desktop
    /// was idle (prevents cold-start GPU IDRs or final resting frames from stranding in the MFT).
    pub fn drain_pending_outputs(&mut self) -> Option<(ActiveVideoCodec, u32, u32, Vec<EncodedVideoUnit>)> {
        let candidate = self.current_candidate();
        if candidate == VideoEncoderCandidate::Tiles {
            return None;
        }
        let codec = candidate.active_codec();
        let (w, h) = self.encoder.as_ref()?.dimensions();
        match self.encoder.as_mut()?.drain_pending_outputs() {
            Ok(units) if !units.is_empty() => {
                let now = Instant::now();
                self.record_encode_success(now);
                self.lossless_tracker.on_video_frame_sent(now);
                Some((codec, w, h, units))
            }
            Ok(_) => None,
            Err(err) => {
                tracing::warn!("Async encoder drain failed ({err}); resetting encoder");
                self.encoder = None;
                self.lossless_tracker.reset();
                self.healthy_encode_since = None;
                self.pending_keyframe = self.is_video_active();
                None
            }
        }
    }

    /// Attempts to encode one VRAM `B8G8R8A8_UNORM` D3D11 texture via zero-copy
    /// `IMFDXGIDeviceManager` + `ID3D11VideoProcessor` (`BGRA -> NV12`).
    ///
    /// Returns:
    /// - `Ok(Some((codec, units)))` when zero-copy GPU encoding emitted encoded access units.
    /// - `Ok(None)` when the zero-copy GPU encoder accepted the texture and is priming (async MFT).
    /// - `Err(())` when zero-copy GPU encoding is unavailable (MFT declined D3D11 or stepped down
    ///   to CPU / Tiles) so the caller should stage this frame to CPU and invoke
    ///   [`Self::encode_frame_with_fallback`].
    #[cfg(target_os = "windows")]
    pub fn encode_gpu_texture_with_fallback(
        &mut self,
        src_tex: &ID3D11Texture2D,
        width: u32,
        height: u32,
        force_keyframe: bool,
        d3d11_device: &(ID3D11Device, ID3D11DeviceContext),
    ) -> Result<Option<(ActiveVideoCodec, Vec<EncodedVideoUnit>)>, ()> {
        let dev_key = d3d11_device.0.as_raw() as usize;
        loop {
            let candidate = self.current_candidate();
            if !candidate.is_hardware() {
                return Err(());
            }

            let need_init = match self.encoder.as_ref() {
                Some(e) => {
                    e.dimensions() != (width, height)
                        || !e.is_zero_copy_gpu()
                        || e.d3d11_device_key() != Some(dev_key)
                }
                None => true,
            };
            let mut want_kf = self.consume_pending_keyframe(force_keyframe);
            if need_init {
                self.encoder = None;
                let ceiling_fps = self.fps_ceiling();
                let eff_fps = self.effective_target_fps();
                let gop_secs = self.config.effective_keyframe_interval_secs();
                match MfVideoEncoder::new_with_d3d11(
                    candidate,
                    width,
                    height,
                    ceiling_fps,
                    self.abr.current_kbps(),
                    gop_secs,
                    Some(d3d11_device.clone()),
                ) {
                    Ok(mut enc) => {
                        if eff_fps != ceiling_fps {
                            enc.set_pacing_and_bitrate(self.abr.current_kbps(), eff_fps, gop_secs);
                        }
                        let zc = enc.is_zero_copy_gpu();
                        tracing::info!(
                            "Initialized Media Foundation {:?} encoder '{}' ({}×{} @ {} kbps{})",
                            candidate,
                            enc.encoder_name(),
                            width,
                            height,
                            self.abr.current_kbps(),
                            if zc { ", Zero-Copy GPU" } else { ", CPU NV12" }
                        );
                        self.encoder = Some(enc);
                        self.status_dirty = true;
                        want_kf = true;
                        if !zc {
                            // Hardware MFT activated cleanly in CPU NV12 mode; preserve keyframe
                            // request across handoff to `encode_frame_with_fallback_d3d11`.
                            self.pending_keyframe = true;
                            return Err(());
                        }
                    }
                    Err(err) => {
                        tracing::warn!(
                            "Media Foundation {:?} encoder init failed ({err}); stepping down fallback chain",
                            candidate
                        );
                        self.step_down_fallback(format!(
                            "{} unavailable — fell back automatically.",
                            candidate.active_codec().badge_label(candidate.is_hardware())
                        ));
                        continue;
                    }
                }
            }

            let encode_res = if let Some(ref mut enc) = self.encoder {
                enc.encode_d3d11_texture(src_tex, width, height, want_kf)
            } else {
                Err("Encoder missing".into())
            };

            match encode_res {
                Ok(units) if !units.is_empty() => {
                    let now = Instant::now();
                    self.record_encode_success(now);
                    self.lossless_tracker.on_video_frame_sent(now);
                    return Ok(Some((candidate.active_codec(), units)));
                }
                Ok(_) => return Ok(None),
                Err(err) => {
                    if self.transient_hw_retries < MAX_TRANSIENT_HW_RETRIES {
                        self.transient_hw_retries = self.transient_hw_retries.saturating_add(1);
                        self.healthy_encode_since = None;
                        self.encoder = None;
                        self.lossless_tracker.reset();
                        self.pending_keyframe = true;
                        tracing::warn!(
                            "Media Foundation {:?} zero-copy GPU encode failed ({err}); resetting encoder (retry {}/{})",
                            candidate,
                            self.transient_hw_retries,
                            MAX_TRANSIENT_HW_RETRIES
                        );
                        return Ok(None);
                    }
                    tracing::warn!(
                        "Media Foundation {:?} zero-copy GPU encode failed ({err}); retrying CPU/fallback path",
                        candidate
                    );
                    self.transient_hw_retries = 0;
                    self.healthy_encode_since = None;
                    self.encoder = None;
                    // Try activating the same hardware candidate in CPU NV12 mode before stepping
                    // down the codec chain so a transient D3D11 surface glitch doesn't drop HW.
                    let ceiling_fps = self.fps_ceiling();
                    let eff_fps = self.effective_target_fps();
                    let gop_secs = self.config.effective_keyframe_interval_secs();
                    match MfVideoEncoder::new_with_d3d11(
                        candidate,
                        width,
                        height,
                        ceiling_fps,
                        self.abr.current_kbps(),
                        gop_secs,
                        None,
                    ) {
                        Ok(mut cpu_hw_enc) => {
                            if eff_fps != ceiling_fps {
                                cpu_hw_enc.set_pacing_and_bitrate(
                                    self.abr.current_kbps(),
                                    eff_fps,
                                    gop_secs,
                                );
                            }
                            tracing::info!(
                                "Switched {:?} encoder '{}' to CPU NV12 upload mode",
                                candidate,
                                cpu_hw_enc.encoder_name()
                            );
                            self.encoder = Some(cpu_hw_enc);
                            self.status_dirty = true;
                            self.pending_keyframe = true;
                            return Err(());
                        }
                        Err(_) => {
                            self.runtime_fallback_active = true;
                            self.step_down_fallback(format!(
                                "{} runtime error — fell back automatically.",
                                candidate.active_codec().badge_label(candidate.is_hardware())
                            ));
                            return Err(());
                        }
                    }
                }
            }
        }
    }

    /// Attempts to encode one captured BGRA frame using the active video candidate. Automatically
    /// walks the fallback chain `HEVC HW → H.264 HW → H.264 SW → Tiles` on init/encode failure!
    /// Returns `Some((codec, EncodedVideoUnit))` when video produced a frame, or `None` when the
    /// session degraded to `Tiles` (caller should fall back to standard tile frame encoding) or
    /// the encoder is priming.
    #[cfg(not(target_os = "windows"))]
    pub fn encode_frame_with_fallback(
        &mut self,
        bgra: &[u8],
        row_pitch: usize,
        width: u32,
        height: u32,
        force_keyframe: bool,
    ) -> Option<(ActiveVideoCodec, Vec<EncodedVideoUnit>)> {
        #[cfg(target_os = "windows")]
        {
            self.encode_frame_with_fallback_d3d11(bgra, row_pitch, width, height, force_keyframe, None)
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (bgra, row_pitch, width, height, force_keyframe);
            None
        }
    }

    #[cfg(target_os = "windows")]
    pub fn encode_frame_with_fallback_d3d11(
        &mut self,
        bgra: &[u8],
        row_pitch: usize,
        width: u32,
        height: u32,
        force_keyframe: bool,
        d3d11_device: Option<&(ID3D11Device, ID3D11DeviceContext)>,
    ) -> Option<(ActiveVideoCodec, Vec<EncodedVideoUnit>)> {
        loop {
            let candidate = self.current_candidate();
            if candidate == VideoEncoderCandidate::Tiles {
                self.encoder = None;
                return None;
            }

            let desired_dev_key = d3d11_device.map(|(d, _)| {
                use windows::core::Interface as _;
                d.as_raw() as usize
            });
            let need_init = match self.encoder.as_ref() {
                Some(e) => {
                    e.dimensions() != (width, height)
                        || (e.is_zero_copy_gpu() && e.d3d11_device_key() != desired_dev_key)
                }
                None => true,
            };
            let mut want_kf = self.consume_pending_keyframe(force_keyframe);
            if need_init {
                self.encoder = None;
                let dev_for_init = if candidate.is_hardware() {
                    d3d11_device.cloned()
                } else {
                    None
                };
                let ceiling_fps = self.fps_ceiling();
                let eff_fps = self.effective_target_fps();
                let gop_secs = self.config.effective_keyframe_interval_secs();
                match MfVideoEncoder::new_with_d3d11(
                    candidate,
                    width,
                    height,
                    ceiling_fps,
                    self.abr.current_kbps(),
                    gop_secs,
                    dev_for_init,
                ) {
                    Ok(mut enc) => {
                        if eff_fps != ceiling_fps {
                            enc.set_pacing_and_bitrate(self.abr.current_kbps(), eff_fps, gop_secs);
                        }
                        tracing::info!(
                            "Initialized Media Foundation {:?} encoder '{}' ({}×{} @ {} kbps{})",
                            candidate,
                            enc.encoder_name(),
                            width,
                            height,
                            self.abr.current_kbps(),
                            if enc.is_zero_copy_gpu() {
                                ", Zero-Copy GPU"
                            } else {
                                ""
                            }
                        );
                        self.encoder = Some(enc);
                        self.status_dirty = true;
                        want_kf = true;
                    }
                    Err(err) => {
                        tracing::warn!(
                            "Media Foundation {:?} encoder init failed ({err}); stepping down fallback chain",
                            candidate
                        );
                        self.step_down_fallback(format!(
                            "{} unavailable — fell back automatically.",
                            candidate.active_codec().badge_label(candidate.is_hardware())
                        ));
                        continue;
                    }
                }
            }

            let encode_res = if let Some(ref mut enc) = self.encoder {
                enc.encode_bgra(bgra, row_pitch, width, height, want_kf)
            } else {
                Err("Encoder missing".into())
            };

            match encode_res {
                Ok(units) if !units.is_empty() => {
                    let now = Instant::now();
                    self.record_encode_success(now);
                    self.lossless_tracker.on_video_frame_sent(now);
                    return Some((candidate.active_codec(), units));
                }
                Ok(_) => return None,
                Err(err) => {
                    let note = format!(
                        "{} runtime error — fell back automatically.",
                        candidate.active_codec().badge_label(candidate.is_hardware())
                    );
                    match self.record_runtime_encode_failure(note) {
                        RuntimeFallbackAction::RetrySameCandidate => {
                            tracing::warn!(
                                "Media Foundation {:?} runtime encode failed ({err}); resetting encoder (retry {}/{})",
                                candidate,
                                self.transient_hw_retries,
                                MAX_TRANSIENT_HW_RETRIES
                            );
                            return None;
                        }
                        RuntimeFallbackAction::StepDown => {
                            tracing::warn!(
                                "Media Foundation {:?} runtime encode failed ({err}); stepping down fallback chain",
                                candidate
                            );
                        }
                    }
                }
            }
        }
    }

    fn step_down_fallback(&mut self, note: String) {
        self.encoder = None;
        self.lossless_tracker.reset();
        if self.plan_idx + 1 < self.plan.len() {
            self.plan_idx += 1;
        }
        self.pending_keyframe = self.is_video_active();
        self.last_fallback_note = Some(note);
        self.status_dirty = true;
    }

    /// Takes a fresh `0x45 VideoCodecStatus` payload whenever active codec, bitrate, or fallback
    /// state changed since the previous emission.
    pub fn take_status_if_dirty(&mut self) -> Option<VideoCodecStatusPayload> {
        if !self.status_dirty {
            return None;
        }
        self.status_dirty = false;
        let cand = self.current_candidate();
        let active_codec = cand.active_codec();
        let encoder_name = self
            .encoder
            .as_ref()
            .map(|e| e.encoder_name().to_string())
            .or_else(|| match cand {
                VideoEncoderCandidate::HevcHw => self.host_caps.hevc_hw_name.clone(),
                VideoEncoderCandidate::H264Hw => self.host_caps.h264_hw_name.clone(),
                VideoEncoderCandidate::H264Sw => self.host_caps.h264_sw_name.clone(),
                VideoEncoderCandidate::Tiles => Some("LZ4/JPEG Adaptive Tiles".into()),
            });
        let has_mobile_bounds = active_codec != ActiveVideoCodec::Tiles
            && (self.config.low_bandwidth_profile
                || self.config.min_bitrate_kbps > 0
                || self.config.max_fps > 0);
        let effective_fps = if has_mobile_bounds {
            self.effective_target_fps()
        } else {
            0
        };
        let min_bitrate_kbps = if has_mobile_bounds {
            self.config.effective_min_bitrate_kbps()
        } else {
            0
        };
        Some(
            VideoCodecStatusPayload {
                active_codec,
                hardware_accelerated: cand.is_hardware(),
                encoder_name,
                target_bitrate_kbps: self.target_bitrate_kbps(),
                lossless_text_refinement: self.config.lossless_text_refinement,
                h264_supported: self.host_caps.h264_supported() && self.client_h264_capable,
                hevc_supported: self.host_caps.hevc_supported() && self.client_hevc_capable,
                hdr_active: self.hdr_active,
                hdr_tone_map: self.config.hdr_tone_map,
                zero_copy_gpu: self.is_zero_copy_gpu(),
                active_video_monitors: if active_codec == ActiveVideoCodec::Tiles {
                    0
                } else {
                    self.active_video_monitors.max(1)
                },
                message: self.last_fallback_note.take(),
                min_bitrate_kbps,
                effective_fps,
                low_bandwidth_profile: has_mobile_bounds && self.config.low_bandwidth_profile,
            }
            .sanitized(),
        )
    }
}

/// Computes the Media Foundation VBR `CODECAPI_AVEncCommonMeanBitRate` value in bps compensated
/// symmetrically for dynamic capture FPS shifts (`effective_fps != mft_fps`) so MF rate control
/// hits the requested wire bitrate per second without under- or over-shooting.
pub(crate) fn compute_mf_rate_control_bitrate_bps(
    target_kbps: u32,
    mft_fps: u32,
    effective_fps: u32,
) -> u32 {
    let mft = mft_fps.clamp(5, 120) as u64;
    let eff = effective_fps.clamp(5, 120) as u64;
    let scaled_kbps = if eff != mft {
        ((target_kbps as u64).saturating_mul(mft) / eff).clamp(
            VIDEO_CELLULAR_MIN_BITRATE_KBPS as u64,
            VIDEO_MAX_BITRATE_KBPS as u64,
        ) as u32
    } else {
        target_kbps.clamp(VIDEO_CELLULAR_MIN_BITRATE_KBPS, VIDEO_MAX_BITRATE_KBPS)
    };
    scaled_kbps
        .saturating_mul(1_000)
        .max(VIDEO_CELLULAR_MIN_BITRATE_KBPS * 1_000)
}

/// Computes `CODECAPI_AVEncMPVGOPSize` (in frames) for the live capture FPS and GOP interval.
pub(crate) fn compute_gop_frames(effective_fps: u32, gop_secs: u32) -> u32 {
    effective_fps.clamp(5, 120).saturating_mul(gop_secs.clamp(2, 10))
}

/// Advances a monotonic 100 ns Media Foundation sample timestamp by one frame duration at
/// `effective_fps`, returning `(sample_time_100ns, sample_duration_100ns)` without ever jumping
/// backwards when cellular FPS tiers change.
pub(crate) fn advance_sample_timestamp_100ns(
    next_sample_time_100ns: &mut i64,
    effective_fps: u32,
) -> (i64, i64) {
    let dur = (10_000_000i64 / i64::from(effective_fps.clamp(5, 120))).max(1);
    let ts = *next_sample_time_100ns;
    *next_sample_time_100ns = ts.saturating_add(dur);
    (ts, dur)
}

/// Computes cellular target FPS with `+150 kbps` upward hysteresis so fluctuating 4G/5G links
/// never rapidly oscillate between 15 / 24 / 30 / ceiling FPS tiers.
pub(crate) fn compute_cellular_fps_tier(bitrate_kbps: u32, current_fps: u32, ceiling_fps: u32) -> u32 {
    let ceiling = ceiling_fps.clamp(VIDEO_MIN_FPS_CAP, 120);
    let tier_15 = 15u32.min(ceiling);
    let tier_24 = 24u32.min(ceiling);
    let tier_30 = 30u32.min(ceiling);
    let cur = current_fps.clamp(VIDEO_MIN_FPS_CAP, ceiling);

    // Step down immediately when bitrate falls below tier thresholds.
    if bitrate_kbps < 600 {
        return tier_15;
    }
    if bitrate_kbps < 1_000 {
        // Stay at 15 until bitrate recovers >= 750 (+150 kbps hysteresis).
        return if cur <= tier_15 && bitrate_kbps < 750 {
            tier_15
        } else {
            tier_24
        };
    }
    if bitrate_kbps < 2_000 {
        return if cur <= tier_15 && bitrate_kbps < 750 {
            tier_15
        } else if cur <= tier_24 && bitrate_kbps < 1_150 {
            tier_24
        } else {
            tier_30
        };
    }
    if cur <= tier_30 && bitrate_kbps < 2_150 {
        tier_30
    } else {
        ceiling
    }
}

#[cfg(target_os = "windows")]
mod win_mf_enc {
    use super::{
        EncodedVideoUnit, advance_sample_timestamp_100ns, compute_gop_frames,
        compute_mf_rate_control_bitrate_bps,
    };
    use crate::d3d11_video::{D3D11BgraToNv12Processor, create_mf_dxgi_device_manager};
    use versyxdesk_core::desktop::native_proto::{
        MAX_NATIVE_FB_HEIGHT, MAX_NATIVE_FB_WIDTH, MAX_VIDEO_FRAME_BYTES, VIDEO_MAX_BITRATE_KBPS,
    };
    use versyxdesk_core::desktop::video_codec::{
        HighResTimer, MfRuntimeGuard, VideoEncoderCandidate, align_even_dim,
        apply_bt709_studio_color_attrs, pack_u64_u32_pair,
    };
    use windows::Win32::Graphics::Direct3D11::{
        ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
    };
    use windows::Win32::Media::MediaFoundation::{
        ICodecAPI, IMF2DBuffer, IMFActivate, IMFDXGIDeviceManager, IMFMediaBuffer,
        IMFMediaEventGenerator, IMFMediaType, IMFSample, IMFTransform, METransformHaveOutput,
        METransformNeedInput, MF_E_NO_EVENTS_AVAILABLE, MF_E_TRANSFORM_NEED_MORE_INPUT,
        MF_E_TRANSFORM_STREAM_CHANGE, MF_EVENT_FLAG_NO_WAIT, MF_MT_AVG_BITRATE, MF_MT_FRAME_RATE,
        MF_MT_FRAME_SIZE, MF_MT_INTERLACE_MODE, MF_MT_MAJOR_TYPE, MF_MT_MPEG2_PROFILE,
        MF_MT_SUBTYPE, MF_MT_TRANSFER_FUNCTION, MF_MT_VIDEO_CHROMA_SITING,
        MF_MT_VIDEO_NOMINAL_RANGE, MF_MT_VIDEO_PRIMARIES, MF_MT_YUV_MATRIX, MF_SA_D3D11_AWARE,
        MF_TRANSFORM_ASYNC, MF_TRANSFORM_ASYNC_UNLOCK, MFCreateDXGISurfaceBuffer,
        MFCreateMediaType, MFCreateMemoryBuffer, MFCreateSample, MFMediaType_Video,
        MFSampleExtension_CleanPoint, MFTEnumEx, MFT_CATEGORY_VIDEO_ENCODER, MFT_ENUM_FLAG_ASYNCMFT,
        MFT_ENUM_FLAG_HARDWARE, MFT_ENUM_FLAG_SORTANDFILTER, MFT_ENUM_FLAG_SYNCMFT,
        MFT_FRIENDLY_NAME_Attribute, MFT_MESSAGE_COMMAND_FLUSH, MFT_MESSAGE_NOTIFY_BEGIN_STREAMING,
        MFT_MESSAGE_NOTIFY_END_OF_STREAM, MFT_MESSAGE_NOTIFY_START_OF_STREAM,
        MFT_MESSAGE_SET_D3D_MANAGER, MFT_OUTPUT_DATA_BUFFER, MFT_OUTPUT_STREAM_PROVIDES_SAMPLES,
        MFT_REGISTER_TYPE_INFO, MFVideoChromaSubsampling_MPEG2, MFVideoFormat_H264,
        MFVideoFormat_HEVC, MFVideoFormat_NV12, MFVideoInterlace_Progressive,
        eAVEncH264VProfile_Main,
    };
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::System::Variant::VARIANT;
    use windows::core::{GUID, Interface, PWSTR};

    // Standard Windows CodecAPI GUIDs (mfapi.h / codecapi.h)
    const CODECAPI_AV_LOW_LATENCY_MODE: GUID =
        GUID::from_u128(0x9c27891a_ed7a_40e1_88e8_b22727a024ee);
    const CODECAPI_AV_ENC_COMMON_RATE_CONTROL_MODE: GUID =
        GUID::from_u128(0x1c0608e9_370c_4710_8a58_cb6181c42423);
    const CODECAPI_AV_ENC_COMMON_MEAN_BIT_RATE: GUID =
        GUID::from_u128(0xf7222374_2144_4815_b550_a37f8e12ee52);
    const CODECAPI_AV_ENC_COMMON_MAX_BIT_RATE: GUID =
        GUID::from_u128(0x9651eae4_39b9_4ebf_85ef_d7f444ec7465);
    const CODECAPI_AV_ENC_COMMON_BUFFER_SIZE: GUID =
        GUID::from_u128(0x0db96574_b6a4_4c8b_8106_3773de0310cd);
    const CODECAPI_AV_ENC_MPV_DEFAULT_B_PICTURE_COUNT: GUID =
        GUID::from_u128(0x8d390aac_dc5c_4200_b57f_814d04babab2);
    const CODECAPI_AV_ENC_MPV_GOP_SIZE: GUID =
        GUID::from_u128(0x95f31b26_95a4_41aa_9303_246a7fc6eef1);
    const CODECAPI_AV_ENC_VIDEO_FORCE_KEY_FRAME: GUID =
        GUID::from_u128(0x398c1b98_8353_475a_9ef2_8f265d260345);

    fn apply_rate_control_bitrate(api: &ICodecAPI, mean_bps: u32) {
        let max_cap_bps = VIDEO_MAX_BITRATE_KBPS.saturating_mul(1_000);
        let max_bps = ((u64::from(mean_bps) * 130) / 100)
            .clamp(u64::from(mean_bps), u64::from(max_cap_bps)) as u32;
        // Tight ~0.5 s VBV buffer prevents multi-megabit scene-cut / IDR spikes over Wi-Fi & 5G.
        let vbv_bytes = ((u64::from(mean_bps) / 8) / 2).clamp(128 * 1024, 4 * 1024 * 1024) as u32;
        let _ = unsafe {
            api.SetValue(&CODECAPI_AV_ENC_COMMON_MEAN_BIT_RATE, &VARIANT::from(mean_bps))
        };
        let _ = unsafe {
            api.SetValue(&CODECAPI_AV_ENC_COMMON_MAX_BIT_RATE, &VARIANT::from(max_bps))
        };
        let _ = unsafe {
            api.SetValue(&CODECAPI_AV_ENC_COMMON_BUFFER_SIZE, &VARIANT::from(vbv_bytes))
        };
    }

    fn read_friendly_name(act: &IMFActivate) -> String {
        let mut ptr = PWSTR::null();
        let mut len = 0u32;
        if unsafe {
            act.GetAllocatedString(&MFT_FRIENDLY_NAME_Attribute, &mut ptr, &mut len)
        }
        .is_ok()
            && !ptr.is_null()
        {
            let slice = unsafe { std::slice::from_raw_parts(ptr.0, len as usize) };
            let raw = String::from_utf16_lossy(slice);
            unsafe { CoTaskMemFree(Some(ptr.0.cast())) };
            let clean: String = raw
                .chars()
                .filter(|c| !c.is_control())
                .collect::<String>()
                .trim()
                .chars()
                .take(80)
                .collect();
            if !clean.is_empty() {
                return clean;
            }
        }
        "Media Foundation Encoder".into()
    }

    pub struct WinMfVideoEncoder {
        pub encoder_name: String,
        pub display_w: u32,
        pub display_h: u32,
        pub zero_copy_gpu: bool,
        pub d3d11_device_key: Option<usize>,
        enc_w: u32,
        enc_h: u32,
        fps: u32,
        effective_fps: u32,
        pending_need_input: u32,
        provides_samples: bool,
        output_buf_size: u32,
        next_sample_time_100ns: i64,
        poll_timer: HighResTimer,
        faulted_or_timed_out: bool,
        // Drop order: cached samples & MFT interfaces drop first -> D3D11 VideoProcessor ->
        // IMFDXGIDeviceManager -> `_mf: MfRuntimeGuard` (MUST ALWAYS BE LAST!).
        cached_out_sample: Option<(IMFSample, IMFMediaBuffer, u32)>,
        event_gen: Option<IMFMediaEventGenerator>,
        codec_api: Option<ICodecAPI>,
        transform: IMFTransform,
        d3d11_converter: Option<D3D11BgraToNv12Processor>,
        dxgi_manager: Option<IMFDXGIDeviceManager>,
        // CRITICAL: MUST remain the LAST field so COM/MF interfaces call `IUnknown::Release()`
        // BEFORE `MFShutdown()` / `CoUninitialize()` runs!
        _mf: MfRuntimeGuard,
    }

    impl WinMfVideoEncoder {
        pub fn new(
            candidate: VideoEncoderCandidate,
            width: u32,
            height: u32,
            fps: u32,
            bitrate_kbps: u32,
            gop_secs: u32,
            d3d11_device: Option<(ID3D11Device, ID3D11DeviceContext)>,
        ) -> Result<Self, String> {
            let mf = MfRuntimeGuard::init()?;
            let enc_w = align_even_dim(width, MAX_NATIVE_FB_WIDTH);
            let enc_h = align_even_dim(height, MAX_NATIVE_FB_HEIGHT);
            let fps = fps.clamp(5, 120);

            let (out_subtype, enum_flags) = match candidate {
                VideoEncoderCandidate::HevcHw => (
                    MFVideoFormat_HEVC,
                    MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER,
                ),
                VideoEncoderCandidate::H264Hw => (
                    MFVideoFormat_H264,
                    MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER,
                ),
                VideoEncoderCandidate::H264Sw => (
                    MFVideoFormat_H264,
                    MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_ASYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER,
                ),
                VideoEncoderCandidate::Tiles => return Err("Tiles is not an MF encoder".into()),
            };

            let out_info = MFT_REGISTER_TYPE_INFO {
                guidMajorType: MFMediaType_Video,
                guidSubtype: out_subtype,
            };
            let mut raw_ptr: *mut Option<IMFActivate> = std::ptr::null_mut();
            let mut count: u32 = 0;
            unsafe {
                MFTEnumEx(
                    MFT_CATEGORY_VIDEO_ENCODER,
                    enum_flags,
                    None,
                    Some(&out_info),
                    &mut raw_ptr,
                    &mut count,
                )
            }
            .map_err(|e| format!("MFTEnumEx({candidate:?}) failed: {e}"))?;

            if raw_ptr.is_null() || count == 0 {
                if !raw_ptr.is_null() {
                    unsafe { CoTaskMemFree(Some(raw_ptr.cast())) };
                }
                return Err(format!("No Media Foundation MFT available for {candidate:?}"));
            }

            let mut activates = Vec::with_capacity(count as usize);
            let slice = unsafe { std::slice::from_raw_parts_mut(raw_ptr, count as usize) };
            for slot in slice.iter_mut() {
                if let Some(a) = slot.take() {
                    activates.push(a);
                }
            }
            unsafe { CoTaskMemFree(Some(raw_ptr.cast())) };

            let mut last_err = format!("Failed activating {candidate:?} encoder MFT");
            for act in activates {
                let name = read_friendly_name(&act);
                let hw_dev_ref = if candidate.is_hardware() {
                    d3d11_device.as_ref()
                } else {
                    None
                };
                // First attempt activation with D3D11 zero-copy when a hardware device is provided;
                // if media-type negotiation fails after binding the D3D11 manager, automatically
                // retry the exact same MFT in CPU NV12 mode so Phase 2 can never regress any GPU.
                let attempt = Self::activate_and_configure(
                    &act,
                    &name,
                    candidate,
                    out_subtype,
                    width,
                    height,
                    enc_w,
                    enc_h,
                    fps,
                    bitrate_kbps,
                    gop_secs,
                    hw_dev_ref,
                )
                .or_else(|gpu_err| {
                    // CRITICAL: `CMFTActivate` caches the activated `IMFTransform` until
                    // `ShutdownObject()` is called. Always shut down the failed D3D11-bound MFT
                    // before retrying CPU NV12 so the retry gets a genuinely clean MFT instance!
                    unsafe {
                        let _ = act.ShutdownObject();
                    }
                    if hw_dev_ref.is_some() {
                        tracing::info!(
                            "Hardware MFT '{name}' failed D3D11 zero-copy setup ({gpu_err}); retrying CPU NV12 mode"
                        );
                        Self::activate_and_configure(
                            &act,
                            &name,
                            candidate,
                            out_subtype,
                            width,
                            height,
                            enc_w,
                            enc_h,
                            fps,
                            bitrate_kbps,
                            gop_secs,
                            None,
                        )
                    } else {
                        Err(gpu_err)
                    }
                });

                match attempt {
                    Ok((
                        transform,
                        codec_api,
                        event_gen,
                        provides_samples,
                        output_buf_size,
                        dxgi_manager,
                        d3d11_converter,
                        d3d11_device_key,
                    )) => {
                        let zero_copy_gpu = dxgi_manager.is_some() && d3d11_converter.is_some();
                        return Ok(Self {
                            encoder_name: name,
                            display_w: width,
                            display_h: height,
                            zero_copy_gpu,
                            d3d11_device_key,
                            enc_w,
                            enc_h,
                            fps,
                            effective_fps: fps,
                            pending_need_input: 0,
                            provides_samples,
                            output_buf_size,
                            next_sample_time_100ns: 0,
                            poll_timer: HighResTimer::new(),
                            faulted_or_timed_out: false,
                            cached_out_sample: None,
                            event_gen,
                            codec_api,
                            transform,
                            d3d11_converter,
                            dxgi_manager,
                            _mf: mf,
                        });
                    }
                    Err(err) => {
                        unsafe {
                            let _ = act.ShutdownObject();
                        }
                        last_err = format!("{name}: {err}");
                    }
                }
            }
            Err(last_err)
        }

        #[allow(clippy::type_complexity, clippy::too_many_arguments)]
        fn activate_and_configure(
            act: &IMFActivate,
            friendly_name: &str,
            candidate: VideoEncoderCandidate,
            out_subtype: GUID,
            display_w: u32,
            display_h: u32,
            enc_w: u32,
            enc_h: u32,
            fps: u32,
            bitrate_kbps: u32,
            gop_secs: u32,
            d3d11_device: Option<&(ID3D11Device, ID3D11DeviceContext)>,
        ) -> Result<
            (
                IMFTransform,
                Option<ICodecAPI>,
                Option<IMFMediaEventGenerator>,
                bool,
                u32,
                Option<IMFDXGIDeviceManager>,
                Option<D3D11BgraToNv12Processor>,
                Option<usize>,
            ),
            String,
        > {
            // RAII detach guard: if setup fails AFTER `MFT_MESSAGE_SET_D3D_MANAGER` succeeds,
            // detach the manager (`0`) before `transform` drops!
            struct D3dManagerDetachGuard<'a> {
                transform: &'a IMFTransform,
                armed: bool,
            }
            impl Drop for D3dManagerDetachGuard<'_> {
                fn drop(&mut self) {
                    if self.armed {
                        unsafe {
                            let _ = self
                                .transform
                                .ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, 0);
                        }
                    }
                }
            }

            // Declare `dxgi_manager` and `d3d11_converter` BEFORE `transform` so on any early
            // error return Rust drops `d3d_detach_guard` -> `transform` -> `d3d11_converter` ->
            // `dxgi_manager` (exact reverse order, releasing the MFT before the D3D manager!).
            let mut dxgi_manager: Option<IMFDXGIDeviceManager> = None;
            let mut d3d11_converter: Option<D3D11BgraToNv12Processor> = None;
            let mut d3d11_device_key: Option<usize> = None;

            let transform: IMFTransform = unsafe { act.ActivateObject() }
                .map_err(|e| format!("ActivateObject failed: {e}"))?;

            let mut is_async = false;
            let mut d3d11_aware = false;
            if let Ok(attrs) = unsafe { transform.GetAttributes() } {
                if unsafe { attrs.GetUINT32(&MF_TRANSFORM_ASYNC) }.unwrap_or(0) != 0 {
                    is_async = true;
                    unsafe { attrs.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1) }
                        .map_err(|e| format!("Failed unlocking async encoder MFT: {e}"))?;
                }
                d3d11_aware = unsafe { attrs.GetUINT32(&MF_SA_D3D11_AWARE) }.unwrap_or(0) != 0;
            }
            let event_gen = if is_async {
                Some(
                    transform
                        .cast::<IMFMediaEventGenerator>()
                        .map_err(|e| format!("Async encoder missing IMFMediaEventGenerator: {e}"))?,
                )
            } else {
                None
            };

            // Bind `IMFDXGIDeviceManager` BEFORE media-type negotiation when the hardware MFT
            // advertises `MF_SA_D3D11_AWARE`. Any refusal gracefully falls back to CPU NV12.
            let mut d3d_detach_guard = D3dManagerDetachGuard {
                transform: &transform,
                armed: false,
            };
            if let Some((dev, ctx)) = d3d11_device
                && candidate.is_hardware()
                && d3d11_aware
            {
                match create_mf_dxgi_device_manager(dev).and_then(|(mgr, _tok)| {
                    let conv = D3D11BgraToNv12Processor::new(
                        dev, ctx, display_w, display_h, enc_w, enc_h, fps,
                    )?;
                    unsafe {
                        transform
                            .ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, mgr.as_raw() as usize)
                            .map_err(|e| format!("MFT_MESSAGE_SET_D3D_MANAGER failed: {e}"))?;
                    }
                    Ok((mgr, conv))
                }) {
                    Ok((mgr, conv)) => {
                        d3d_detach_guard.armed = true;
                        dxgi_manager = Some(mgr);
                        d3d11_converter = Some(conv);
                        d3d11_device_key = Some(dev.as_raw() as usize);
                    }
                    Err(err) => {
                        tracing::info!(
                            "Hardware MFT '{friendly_name}' declined D3D11 zero-copy ({err}); using CPU NV12"
                        );
                    }
                }
            }

            let codec_api = transform.cast::<ICodecAPI>().ok();
            let bitrate_bps = compute_mf_rate_control_bitrate_bps(bitrate_kbps, fps, fps);
            let gop_frames = compute_gop_frames(fps, gop_secs);

            if let Some(ref api) = codec_api {
                // Best-effort low-latency real-time tuning: zero B-frames + PeakConstrainedVBR
                // (1.3× ceiling + 0.5 s VBV buffer) so scene cuts & IDRs never cause multi-frame
                // bufferbloat bursts over Wi-Fi, 5G, or Tailscale.
                let _ = unsafe { api.SetValue(&CODECAPI_AV_LOW_LATENCY_MODE, &VARIANT::from(true)) };
                let _ = unsafe {
                    api.SetValue(
                        &CODECAPI_AV_ENC_COMMON_RATE_CONTROL_MODE,
                        &VARIANT::from(1u32), // eAVEncCommonRateControlMode_PeakConstrainedVBR
                    )
                };
                apply_rate_control_bitrate(api, bitrate_bps);
                let _ = unsafe {
                    api.SetValue(
                        &CODECAPI_AV_ENC_MPV_DEFAULT_B_PICTURE_COUNT,
                        &VARIANT::from(0u32),
                    )
                };
                let _ = unsafe {
                    api.SetValue(&CODECAPI_AV_ENC_MPV_GOP_SIZE, &VARIANT::from(gop_frames))
                };
            }

            let out_type: IMFMediaType = unsafe { MFCreateMediaType() }
                .map_err(|e| format!("MFCreateMediaType(out) failed: {e}"))?;
            unsafe {
                out_type
                    .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
                    .map_err(|e| format!("out SetGUID(major) failed: {e}"))?;
                out_type
                    .SetGUID(&MF_MT_SUBTYPE, &out_subtype)
                    .map_err(|e| format!("out SetGUID(subtype) failed: {e}"))?;
                out_type
                    .SetUINT32(&MF_MT_AVG_BITRATE, bitrate_bps)
                    .map_err(|e| format!("out SetUINT32(bitrate) failed: {e}"))?;
                out_type
                    .SetUINT64(&MF_MT_FRAME_SIZE, pack_u64_u32_pair(enc_w, enc_h))
                    .map_err(|e| format!("out SetUINT64(size) failed: {e}"))?;
                out_type
                    .SetUINT64(&MF_MT_FRAME_RATE, pack_u64_u32_pair(fps, 1))
                    .map_err(|e| format!("out SetUINT64(fps) failed: {e}"))?;
                out_type
                    .SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)
                    .map_err(|e| format!("out SetUINT32(interlace) failed: {e}"))?;
                apply_bt709_studio_color_attrs(&out_type);
                if dxgi_manager.is_some() {
                    // Align chroma siting hint with D3D11 `DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709`.
                    let _ = out_type.SetUINT32(
                        &MF_MT_VIDEO_CHROMA_SITING,
                        MFVideoChromaSubsampling_MPEG2.0 as u32,
                    );
                }
                if matches!(
                    candidate,
                    VideoEncoderCandidate::H264Hw | VideoEncoderCandidate::H264Sw
                ) {
                    let _ = out_type.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_Main.0 as u32);
                }
                transform
                    .SetOutputType(0, &out_type, 0)
                    .map_err(|e| format!("Encoder SetOutputType failed: {e}"))?;
            }

            let in_type: IMFMediaType = unsafe { MFCreateMediaType() }
                .map_err(|e| format!("MFCreateMediaType(in) failed: {e}"))?;
            unsafe {
                in_type
                    .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
                    .map_err(|e| format!("in SetGUID(major) failed: {e}"))?;
                in_type
                    .SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)
                    .map_err(|e| format!("in SetGUID(NV12) failed: {e}"))?;
                in_type
                    .SetUINT64(&MF_MT_FRAME_SIZE, pack_u64_u32_pair(enc_w, enc_h))
                    .map_err(|e| format!("in SetUINT64(size) failed: {e}"))?;
                in_type
                    .SetUINT64(&MF_MT_FRAME_RATE, pack_u64_u32_pair(fps, 1))
                    .map_err(|e| format!("in SetUINT64(fps) failed: {e}"))?;
                in_type
                    .SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)
                    .map_err(|e| format!("in SetUINT32(interlace) failed: {e}"))?;
                apply_bt709_studio_color_attrs(&in_type);
                if dxgi_manager.is_some() {
                    let _ = in_type.SetUINT32(
                        &MF_MT_VIDEO_CHROMA_SITING,
                        MFVideoChromaSubsampling_MPEG2.0 as u32,
                    );
                }
                transform
                    .SetInputType(0, &in_type, 0)
                    .map_err(|e| format!("Encoder SetInputType(NV12) failed: {e}"))?;
            }

            // Re-assert low-latency + PeakConstrainedVBR settings AFTER SetOutputType/SetInputType
            // so MFTs (QSV/AMF/NVENC) that reset CodecAPI defaults upon type negotiation honor our
            // zero-lookahead, peak-bounded rate control config.
            if let Some(ref api) = codec_api {
                let _ = unsafe { api.SetValue(&CODECAPI_AV_LOW_LATENCY_MODE, &VARIANT::from(true)) };
                let _ = unsafe {
                    api.SetValue(
                        &CODECAPI_AV_ENC_COMMON_RATE_CONTROL_MODE,
                        &VARIANT::from(1u32), // eAVEncCommonRateControlMode_PeakConstrainedVBR
                    )
                };
                apply_rate_control_bitrate(api, bitrate_bps);
                let _ = unsafe {
                    api.SetValue(
                        &CODECAPI_AV_ENC_MPV_DEFAULT_B_PICTURE_COUNT,
                        &VARIANT::from(0u32),
                    )
                };
                let _ = unsafe {
                    api.SetValue(
                        &CODECAPI_AV_ENC_MPV_GOP_SIZE,
                        &VARIANT::from(gop_frames),
                    )
                };
            }

            Self::log_output_color_attrs(&transform, "negotiated");

            let out_stream_info = unsafe { transform.GetOutputStreamInfo(0) }
                .map_err(|e| format!("Encoder GetOutputStreamInfo failed: {e}"))?;
            let provides_samples =
                (out_stream_info.dwFlags & (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32)) != 0;
            let output_buf_size = out_stream_info
                .cbSize
                .max((enc_w * enc_h).min(MAX_VIDEO_FRAME_BYTES as u32))
                .max(256 * 1024);

            unsafe {
                let _ = transform.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0);
                let _ = transform.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0);
            }

            // Disarm detach guard now that `WinMfVideoEncoder` owns both `transform` and
            // `dxgi_manager` and will cleanly detach in `Drop`.
            d3d_detach_guard.armed = false;
            drop(d3d_detach_guard);

            Ok((
                transform,
                codec_api,
                event_gen,
                provides_samples,
                output_buf_size,
                dxgi_manager,
                d3d11_converter,
                d3d11_device_key,
            ))
        }

        fn log_output_color_attrs(transform: &IMFTransform, context: &str) {
            if let Ok(cur_out) = unsafe { transform.GetOutputCurrentType(0) } {
                tracing::debug!(
                    "Encoder {context} OUT color: matrix={:?} range={:?} primaries={:?} transfer={:?} chroma={:?}",
                    unsafe { cur_out.GetUINT32(&MF_MT_YUV_MATRIX) }.ok(),
                    unsafe { cur_out.GetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE) }.ok(),
                    unsafe { cur_out.GetUINT32(&MF_MT_VIDEO_PRIMARIES) }.ok(),
                    unsafe { cur_out.GetUINT32(&MF_MT_TRANSFER_FUNCTION) }.ok(),
                    unsafe { cur_out.GetUINT32(&MF_MT_VIDEO_CHROMA_SITING) }.ok(),
                );
            }
        }

        pub fn set_bitrate_kbps(&mut self, bitrate_kbps: u32) {
            if let Some(ref api) = self.codec_api {
                let bps =
                    compute_mf_rate_control_bitrate_bps(bitrate_kbps, self.fps, self.effective_fps);
                apply_rate_control_bitrate(api, bps);
            }
        }

        pub fn set_pacing_and_bitrate(
            &mut self,
            bitrate_kbps: u32,
            effective_fps: u32,
            gop_secs: u32,
        ) {
            self.effective_fps = effective_fps.clamp(5, 120);
            if let Some(ref api) = self.codec_api {
                let bps =
                    compute_mf_rate_control_bitrate_bps(bitrate_kbps, self.fps, self.effective_fps);
                let gop_frames = compute_gop_frames(self.effective_fps, gop_secs);
                apply_rate_control_bitrate(api, bps);
                let _ = unsafe {
                    api.SetValue(&CODECAPI_AV_ENC_MPV_GOP_SIZE, &VARIANT::from(gop_frames))
                };
            }
        }

        fn build_dxgi_nv12_sample(
            &mut self,
            nv12_tex: &ID3D11Texture2D,
            nv12_len: usize,
        ) -> Result<IMFSample, String> {
            // Advance sample timestamps by negotiated `self.fps` (NOT `self.effective_fps`) so
            // timestamp-paced MFTs do NOT double-compensate bitrate alongside
            // `compute_mf_rate_control_bitrate_bps` (which already scales by `fps / effective_fps`).
            let (sample_time, frame_dur_100ns) =
                advance_sample_timestamp_100ns(&mut self.next_sample_time_100ns, self.fps);
            let sample: IMFSample = unsafe { MFCreateSample() }
                .map_err(|e| format!("MFCreateSample(enc gpu in) failed: {e}"))?;
            let buf: IMFMediaBuffer = unsafe {
                MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, nv12_tex, 0, false)
            }
            .map_err(|e| format!("MFCreateDXGISurfaceBuffer failed: {e}"))?;
            let contiguous_len = if let Ok(buf2d) = buf.cast::<IMF2DBuffer>() {
                unsafe { buf2d.GetContiguousLength() }.unwrap_or(nv12_len as u32)
            } else {
                nv12_len as u32
            };
            unsafe {
                buf.SetCurrentLength(contiguous_len)
                    .map_err(|e| format!("DXGI enc input SetCurrentLength failed: {e}"))?;
                sample
                    .AddBuffer(&buf)
                    .map_err(|e| format!("DXGI enc input AddBuffer failed: {e}"))?;
                let _ = sample.SetSampleTime(sample_time);
                let _ = sample.SetSampleDuration(frame_dur_100ns);
            }
            Ok(sample)
        }

        pub fn encode_d3d11_texture(
            &mut self,
            src_tex: &ID3D11Texture2D,
            width: u32,
            height: u32,
            force_keyframe: bool,
        ) -> Result<Vec<EncodedVideoUnit>, String> {
            let ew = align_even_dim(width, MAX_NATIVE_FB_WIDTH);
            let eh = align_even_dim(height, MAX_NATIVE_FB_HEIGHT);
            if ew != self.enc_w || eh != self.enc_h {
                return Err(format!(
                    "Encoder dimension mismatch ({ew}×{eh} != {}×{})",
                    self.enc_w, self.enc_h
                ));
            }
            let nv12_len = versyxdesk_core::desktop::video_codec::nv12_buffer_len(ew, eh)
                .ok_or_else(|| "NV12 size overflow".to_string())?;
            let nv12_tex = {
                let conv = self
                    .d3d11_converter
                    .as_mut()
                    .ok_or_else(|| "Zero-copy D3D11 converter not active".to_string())?;
                conv.convert_bgra_texture(src_tex)?
            };
            let sample = self.build_dxgi_nv12_sample(&nv12_tex, nv12_len)?;
            self.submit_sample(sample, force_keyframe)
        }

        pub fn encode_bgra(
            &mut self,
            bgra: &[u8],
            row_pitch: usize,
            width: u32,
            height: u32,
            force_keyframe: bool,
        ) -> Result<Vec<EncodedVideoUnit>, String> {
            let ew = align_even_dim(width, MAX_NATIVE_FB_WIDTH);
            let eh = align_even_dim(height, MAX_NATIVE_FB_HEIGHT);
            if ew != self.enc_w || eh != self.enc_h {
                return Err(format!(
                    "Encoder dimension mismatch ({ew}×{eh} != {}×{})",
                    self.enc_w, self.enc_h
                ));
            }
            let nv12_len = versyxdesk_core::desktop::video_codec::nv12_buffer_len(ew, eh)
                .ok_or_else(|| "NV12 size overflow".to_string())?;

            // If this encoder is bound to `IMFDXGIDeviceManager`, upload rare CPU BGRA frames
            // (e.g. one-shot GDI bootstrap) through the D3D11 VideoProcessor so the MFT keeps
            // receiving DXGI NV12 samples cleanly without needing teardown/recreation.
            if self.zero_copy_gpu && self.d3d11_converter.is_some() {
                let nv12_tex = {
                    let conv = self
                        .d3d11_converter
                        .as_mut()
                        .ok_or_else(|| "Zero-copy D3D11 converter missing".to_string())?;
                    conv.convert_bgra_slice(bgra, row_pitch, width, height)?
                };
                let sample = self.build_dxgi_nv12_sample(&nv12_tex, nv12_len)?;
                return self.submit_sample(sample, force_keyframe);
            }

            // Write BGRA -> BT.709 NV12 directly into the locked `IMFMediaBuffer` BEFORE consuming
            // an Async MFT NeedInput token — saves 12.4 MB RAM + 746 MB/s memcpy at 4K60 and keeps
            // token accounting exact if allocation fails.
            let sample: IMFSample = unsafe { MFCreateSample() }
                .map_err(|e| format!("MFCreateSample(enc in) failed: {e}"))?;
            let buf: IMFMediaBuffer = unsafe { MFCreateMemoryBuffer(nv12_len as u32) }
                .map_err(|e| format!("MFCreateMemoryBuffer(enc in) failed: {e}"))?;
            let mut ptr: *mut u8 = std::ptr::null_mut();
            let mut max_len: u32 = 0;
            unsafe {
                buf.Lock(&mut ptr, Some(&mut max_len), None)
                    .map_err(|e| format!("Enc input Lock failed: {e}"))?;
            }
            let conv_res = if !ptr.is_null() && (max_len as usize) >= nv12_len {
                let dst = unsafe { std::slice::from_raw_parts_mut(ptr, nv12_len) };
                versyxdesk_core::desktop::video_codec::bgra_to_nv12_bt709_into_slice(
                    bgra, row_pitch, width, height, dst,
                )
            } else {
                Err(format!(
                    "Enc input buffer too small ({max_len} < {nv12_len})"
                ))
            };
            unsafe {
                let _ = buf.Unlock();
            }
            conv_res?;
            // Advance sample timestamps by negotiated `self.fps` (consistent with
            // `compute_mf_rate_control_bitrate_bps` so cellular FPS throttling never double-scales).
            let (sample_time, frame_dur_100ns) =
                advance_sample_timestamp_100ns(&mut self.next_sample_time_100ns, self.fps);
            unsafe {
                buf.SetCurrentLength(nv12_len as u32)
                    .map_err(|e| format!("Enc input SetCurrentLength failed: {e}"))?;
                sample
                    .AddBuffer(&buf)
                    .map_err(|e| format!("Enc input AddBuffer failed: {e}"))?;
                let _ = sample.SetSampleTime(sample_time);
                let _ = sample.SetSampleDuration(frame_dur_100ns);
            }
            self.submit_sample(sample, force_keyframe)
        }

        fn submit_sample(
            &mut self,
            sample: IMFSample,
            force_keyframe: bool,
        ) -> Result<Vec<EncodedVideoUnit>, String> {
            if force_keyframe && let Some(ref api) = self.codec_api {
                let _ = unsafe {
                    api.SetValue(
                        &CODECAPI_AV_ENC_VIDEO_FORCE_KEY_FRAME,
                        &VARIANT::from(1u32),
                    )
                };
            }

            let mut produced: Vec<EncodedVideoUnit> = Vec::with_capacity(2);
            if self.event_gen.is_some() {
                // Async MFT contract (NVENC / QSV / AMF): NEVER call ProcessInput without a
                // matched METransformNeedInput token, and NEVER discard NeedInput tokens while
                // draining METransformHaveOutput (pulling output immediately unblocks input slots).
                let deadline = std::time::Instant::now() + super::ASYNC_MFT_NEED_INPUT_TIMEOUT;
                while self.pending_need_input == 0 {
                    let mut progressed = false;
                    for _ in 0..32 {
                        let ev = {
                            let Some(ref eg) = self.event_gen else {
                                break;
                            };
                            match unsafe { eg.GetEvent(MF_EVENT_FLAG_NO_WAIT) } {
                                Ok(ev) => ev,
                                Err(e) if e.code() == MF_E_NO_EVENTS_AVAILABLE => break,
                                Err(e) => {
                                    self.faulted_or_timed_out = true;
                                    return Err(format!("Async encoder GetEvent failed: {e}"));
                                }
                            }
                        };
                        let ty = unsafe { ev.GetType() }.unwrap_or(0);
                        if ty == METransformNeedInput.0 as u32 {
                            self.pending_need_input = self.pending_need_input.saturating_add(1);
                            progressed = true;
                            break;
                        } else if ty == METransformHaveOutput.0 as u32 {
                            if let Some(u) = self.pull_one_output().inspect_err(|_| {
                                self.faulted_or_timed_out = true;
                            })? {
                                produced.push(u);
                            }
                            progressed = true;
                        }
                    }
                    if self.pending_need_input > 0 {
                        break;
                    }
                    if std::time::Instant::now() >= deadline {
                        self.faulted_or_timed_out = true;
                        return Err("Async encoder MFT timed out waiting for NeedInput".into());
                    }
                    if !progressed {
                        self.poll_timer.sleep(std::time::Duration::from_micros(500));
                    }
                }
                self.pending_need_input = self.pending_need_input.saturating_sub(1);
            }

            let pre_input_len = produced.len();
            unsafe {
                self.transform.ProcessInput(0, &sample, 0).map_err(|e| {
                    self.faulted_or_timed_out = true;
                    format!("Encoder ProcessInput failed: {e}")
                })?;
            }

            if self.event_gen.is_some() {
                // Poll briefly (up to 12 ms) until an output finishes AFTER this `ProcessInput`
                // (`produced.len() > pre_input_len`), preventing permanent +1-frame pipeline lag
                // whenever a prior frame drained before `ProcessInput`.
                let output_deadline =
                    std::time::Instant::now() + std::time::Duration::from_millis(12);
                loop {
                    let mut drained_any = false;
                    for _ in 0..32 {
                        let ev = {
                            let Some(ref eg) = self.event_gen else {
                                break;
                            };
                            match unsafe { eg.GetEvent(MF_EVENT_FLAG_NO_WAIT) } {
                                Ok(ev) => ev,
                                Err(e) if e.code() == MF_E_NO_EVENTS_AVAILABLE => break,
                                Err(e) => {
                                    self.faulted_or_timed_out = true;
                                    return Err(format!(
                                        "Async encoder output GetEvent failed: {e}"
                                    ));
                                }
                            }
                        };
                        drained_any = true;
                        let ty = unsafe { ev.GetType() }.unwrap_or(0);
                        if ty == METransformNeedInput.0 as u32 {
                            self.pending_need_input = self.pending_need_input.saturating_add(1);
                        } else if ty == METransformHaveOutput.0 as u32
                            && let Some(u) = self.pull_one_output().inspect_err(|_| {
                                self.faulted_or_timed_out = true;
                            })?
                        {
                            produced.push(u);
                        }
                    }
                    if produced.len() > pre_input_len || std::time::Instant::now() >= output_deadline
                    {
                        break;
                    }
                    if !drained_any {
                        self.poll_timer.sleep(std::time::Duration::from_micros(500));
                    }
                }
                return Ok(produced);
            }

            // Sync MFT drain (usually produces 1 packet per input in low-latency zero-B mode)
            for _ in 0..8 {
                match self.pull_one_output()? {
                    Some(u) => produced.push(u),
                    None => break,
                }
            }
            Ok(produced)
        }

        pub fn drain_pending_outputs(&mut self) -> Result<Vec<EncodedVideoUnit>, String> {
            let mut produced = Vec::new();
            if self.event_gen.is_some() {
                for _ in 0..32 {
                    let ev = {
                        let Some(ref eg) = self.event_gen else {
                            break;
                        };
                        match unsafe { eg.GetEvent(MF_EVENT_FLAG_NO_WAIT) } {
                            Ok(ev) => ev,
                            Err(e) if e.code() == MF_E_NO_EVENTS_AVAILABLE => break,
                            Err(e) => {
                                self.faulted_or_timed_out = true;
                                return Err(format!("Async encoder drain GetEvent failed: {e}"));
                            }
                        }
                    };
                    let ty = unsafe { ev.GetType() }.unwrap_or(0);
                    if ty == METransformNeedInput.0 as u32 {
                        self.pending_need_input = self.pending_need_input.saturating_add(1);
                    } else if ty == METransformHaveOutput.0 as u32
                        && let Some(u) = self.pull_one_output().inspect_err(|_| {
                            self.faulted_or_timed_out = true;
                        })?
                    {
                        produced.push(u);
                    }
                }
            }
            Ok(produced)
        }

        fn pull_one_output(&mut self) -> Result<Option<EncodedVideoUnit>, String> {
            // Bounded retry loop on MF_E_TRANSFORM_STREAM_CHANGE (re-negotiates output type and
            // never recurses unboundedly).
            for _ in 0..3 {
                let out_sample_opt: Option<IMFSample> = if self.provides_samples {
                    None
                } else {
                    let need_alloc = match self.cached_out_sample.as_ref() {
                        Some((_, _, cap)) => *cap < self.output_buf_size,
                        None => true,
                    };
                    let (s, b, _) = if need_alloc {
                        let s: IMFSample = unsafe { MFCreateSample() }
                            .map_err(|e| format!("MFCreateSample(enc out) failed: {e}"))?;
                        let b: IMFMediaBuffer =
                            unsafe { MFCreateMemoryBuffer(self.output_buf_size) }
                                .map_err(|e| format!("MFCreateMemoryBuffer(enc out) failed: {e}"))?;
                        unsafe {
                            s.AddBuffer(&b)
                                .map_err(|e| format!("Enc output AddBuffer failed: {e}"))?;
                        }
                        &*self.cached_out_sample.insert((s, b, self.output_buf_size))
                    } else if let Some(entry) = self.cached_out_sample.as_ref() {
                        entry
                    } else {
                        return Err("Cached encoder output sample missing".into());
                    };
                    // CRITICAL: clear all `IMFSample` attributes (including `MFSampleExtension_CleanPoint`)
                    // before reusing a cached sample so IDR keyframe flags never leak onto P-frames!
                    unsafe {
                        let _ = s.DeleteAllItems();
                        let _ = b.SetCurrentLength(0);
                    }
                    Some(s.clone())
                };

                let mut out_buf = [MFT_OUTPUT_DATA_BUFFER {
                    dwStreamID: 0,
                    pSample: std::mem::ManuallyDrop::new(out_sample_opt),
                    dwStatus: 0,
                    pEvents: std::mem::ManuallyDrop::new(None),
                }];
                let mut status = 0u32;
                let res = unsafe { self.transform.ProcessOutput(0, &mut out_buf, &mut status) };

                let out_sample = unsafe { std::mem::ManuallyDrop::take(&mut out_buf[0].pSample) };
                let _out_events = unsafe { std::mem::ManuallyDrop::take(&mut out_buf[0].pEvents) };

                match res {
                    Ok(()) => {
                        let Some(sample) = out_sample else {
                            return Ok(None);
                        };
                        let is_keyframe =
                            unsafe { sample.GetUINT32(&MFSampleExtension_CleanPoint) }
                                .unwrap_or(0)
                                != 0;
                        let buf: IMFMediaBuffer = unsafe { sample.ConvertToContiguousBuffer() }
                            .map_err(|e| format!("Enc ConvertToContiguousBuffer failed: {e}"))?;
                        let mut ptr: *mut u8 = std::ptr::null_mut();
                        let mut cur_len: u32 = 0;
                        unsafe {
                            buf.Lock(&mut ptr, None, Some(&mut cur_len))
                                .map_err(|e| format!("Enc output Lock failed: {e}"))?;
                        }
                        let data = if !ptr.is_null() && cur_len > 0 {
                            let len = (cur_len as usize).min(MAX_VIDEO_FRAME_BYTES);
                            let v = unsafe { std::slice::from_raw_parts(ptr, len) }.to_vec();
                            unsafe {
                                let _ = buf.Unlock();
                            }
                            if cur_len as usize > MAX_VIDEO_FRAME_BYTES {
                                return Err(format!(
                                    "Encoded video frame ({cur_len} B) exceeded {MAX_VIDEO_FRAME_BYTES} B cap"
                                ));
                            }
                            v
                        } else {
                            unsafe {
                                let _ = buf.Unlock();
                            }
                            return Ok(None);
                        };
                        return Ok(Some(EncodedVideoUnit { data, is_keyframe }));
                    }
                    Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(None),
                    Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                        self.cached_out_sample = None;
                        let new_out = unsafe { self.transform.GetOutputAvailableType(0, 0) }
                            .map_err(|e2| {
                                format!("Encoder stream-change GetOutputAvailableType failed: {e2}")
                            })?;
                        apply_bt709_studio_color_attrs(&new_out);
                        if self.zero_copy_gpu {
                            let _ = unsafe {
                                new_out.SetUINT32(
                                    &MF_MT_VIDEO_CHROMA_SITING,
                                    MFVideoChromaSubsampling_MPEG2.0 as u32,
                                )
                            };
                        }
                        unsafe { self.transform.SetOutputType(0, &new_out, 0) }.map_err(|e2| {
                            format!("Encoder stream-change SetOutputType failed: {e2}")
                        })?;
                        Self::log_output_color_attrs(&self.transform, "stream-change");
                        if let Ok(info) = unsafe { self.transform.GetOutputStreamInfo(0) } {
                            self.provides_samples = (info.dwFlags
                                & (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32))
                                != 0;
                            if info.cbSize > 0 {
                                self.output_buf_size = self.output_buf_size.max(info.cbSize);
                            }
                        }
                        continue;
                    }
                    Err(e) => return Err(format!("Encoder ProcessOutput failed: {e}")),
                }
            }
            Err("Encoder ProcessOutput exceeded MF_E_TRANSFORM_STREAM_CHANGE retry limit".into())
        }
    }

    impl Drop for WinMfVideoEncoder {
        fn drop(&mut self) {
            unsafe {
                // Skip END_OF_STREAM drain on a timed-out/faulted async GPU MFT so teardown
                // doesn't stall 5-6s waiting for a wedged driver pipeline to drain.
                if !self.faulted_or_timed_out {
                    let _ = self.transform.ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
                }
                let _ = self.transform.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0);
                if self.dxgi_manager.is_some() {
                    let _ = self.transform.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, 0);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use versyxdesk_core::desktop::video_codec::{
        MfVideoDecoder, probe_client_video_capabilities, probe_host_video_capabilities,
    };

    #[test]
    fn abr_controller_scales_down_on_congestion_and_ramps_up_smoothly() {
        let t0 = Instant::now();
        let mut abr = AbrController::new(15_000);
        let initial = abr.current_kbps();
        assert!((VIDEO_MIN_BITRATE_KBPS..=15_000).contains(&initial));

        // Healthy LAN latency ramps bitrate smoothly toward ceiling
        let mut t = t0 + Duration::from_millis(600);
        let up = abr.evaluate(t, 12, 0, 15_000).expect("should ramp up");
        assert!(up > initial);

        // Queue drop triggers immediate multiplicative backoff without waiting 500ms
        t += Duration::from_millis(100);
        let down = abr.evaluate(t, 40, 1, 15_000).expect("should back off");
        assert!(down < up);
        assert!(down >= VIDEO_MIN_BITRATE_KBPS);

        // User lowering ceiling to 3 Mbps clamps immediately
        t += Duration::from_millis(50);
        let clamped = abr.evaluate(t, 10, 0, 3_000).expect("should clamp");
        assert_eq!(clamped, 3_000);

        // Extreme congestion never drops below VIDEO_MIN_BITRATE_KBPS (1.5 Mbps)
        for _ in 0..10 {
            t += Duration::from_millis(600);
            let _ = abr.evaluate(t, 500, 3, 3_000);
        }
        assert_eq!(abr.current_kbps(), VIDEO_MIN_BITRATE_KBPS);
    }

    #[test]
    fn abr_controller_paces_drop_backoff_and_apply_ceiling_never_decays_without_pressure() {
        let mut abr = AbrController::new(12_000);
        let t0 = Instant::now();
        // First queue drop backs off immediately
        let after_drop1 = abr
            .evaluate(t0, 20, 1, 15_000)
            .expect("initial drop should trigger backoff");
        assert!(after_drop1 < 12_000);
        // Second drop 50 ms later (< 250 ms cooldown) must NOT compound-collapse bitrate
        assert_eq!(
            abr.evaluate(t0 + Duration::from_millis(50), 20, 1, 15_000),
            None,
            "consecutive drops within 250ms backoff window must be paced"
        );
        // Raising ceiling via apply_ceiling does NOT decay bitrate; lowering ceiling clamps cleanly
        assert_eq!(abr.apply_ceiling(20_000), None);
        assert_eq!(abr.current_kbps(), after_drop1);
        assert_eq!(abr.apply_ceiling(4_000), Some(4_000));
        assert_eq!(abr.current_kbps(), 4_000);
    }

    #[test]
    fn lossless_refinement_tracker_debounces_750ms_and_fires_once_per_motion_burst() {
        let mut tracker = LosslessRefinementTracker::new();
        let t0 = Instant::now();
        assert!(!tracker.should_emit_polish(t0, true));

        tracker.on_video_frame_sent(t0);
        assert!(!tracker.should_emit_polish(t0 + Duration::from_millis(500), true));
        assert!(!tracker.should_emit_polish(t0 + Duration::from_millis(800), false));
        assert!(tracker.should_emit_polish(t0 + Duration::from_millis(760), true));

        tracker.on_polish_sent();
        assert!(!tracker.should_emit_polish(t0 + Duration::from_millis(1_200), true));
    }

    #[test]
    fn host_video_session_reconfigure_and_status_transitions() {
        use versyxdesk_core::desktop::native_proto::VideoCodecMode;

        let caps = HostVideoCapabilities {
            h264_hw: true,
            h264_sw: true,
            hevc_hw: true,
            h264_hw_name: Some("Mock H.264 HW".into()),
            h264_sw_name: Some("Mock H.264 SW".into()),
            hevc_hw_name: Some("Mock HEVC HW".into()),
        };
        let mut sess = HostVideoSession::new(caps, true, true, 60);
        assert!(sess.client_supports_video());
        assert_eq!(sess.current_candidate(), VideoEncoderCandidate::HevcHw);
        let st0 = sess.take_status_if_dirty().expect("initial dirty status");
        assert_eq!(st0.active_codec, ActiveVideoCodec::Hevc);
        assert!(st0.hardware_accelerated);
        assert!(st0.hevc_supported);
        assert!(sess.take_status_if_dirty().is_none());

        // Switching to Tiles immediately drops active codec to Tiles and sets bitrate 0
        assert!(sess.reconfigure(VideoCodecConfigPayload {
            mode: VideoCodecMode::Tiles,
            max_bitrate_kbps: 0,
            lossless_text_refinement: true,
            ..Default::default()
        }));
        assert!(!sess.is_video_active());
        let st_tiles = sess.take_status_if_dirty().expect("tiles status");
        assert_eq!(st_tiles.active_codec, ActiveVideoCodec::Tiles);
        assert!(!st_tiles.hardware_accelerated);
        assert_eq!(st_tiles.target_bitrate_kbps, 0);

        // Switching to explicit H.264 selects H264Hw (skipping HevcHw) and clamps bitrate ceiling
        assert!(sess.reconfigure(VideoCodecConfigPayload {
            mode: VideoCodecMode::H264,
            max_bitrate_kbps: 3_000,
            lossless_text_refinement: false,
            ..Default::default()
        }));
        assert_eq!(sess.current_candidate(), VideoEncoderCandidate::H264Hw);
        assert!(!sess.lossless_text_refinement_enabled());
        let st_h264 = sess.take_status_if_dirty().expect("h264 status");
        assert_eq!(st_h264.active_codec, ActiveVideoCodec::H264);
        assert!(!st_h264.lossless_text_refinement);
        assert!(
            st_h264.target_bitrate_kbps <= 3_000 && st_h264.target_bitrate_kbps >= VIDEO_MIN_BITRATE_KBPS,
            "simultaneous mode + bitrate ceiling change must clamp immediately (got {})",
            st_h264.target_bitrate_kbps
        );

        // HDR active flag and tone-map operator changes mark status dirty cleanly
        assert!(!st_h264.hdr_active);
        assert_eq!(
            st_h264.hdr_tone_map,
            versyxdesk_core::desktop::hdr::HdrToneMapOperator::Aces
        );
        sess.set_hdr_active(true);
        let st_hdr = sess.take_status_if_dirty().expect("hdr_active flip marks dirty");
        assert!(st_hdr.hdr_active);
        assert!(sess.take_status_if_dirty().is_none());

        assert!(!sess.reconfigure(VideoCodecConfigPayload {
            mode: VideoCodecMode::H264,
            max_bitrate_kbps: 3_000,
            lossless_text_refinement: false,
            hdr_tone_map: versyxdesk_core::desktop::hdr::HdrToneMapOperator::Reinhard,
            ..Default::default()
        }));
        assert_eq!(
            sess.hdr_tone_map(),
            versyxdesk_core::desktop::hdr::HdrToneMapOperator::Reinhard
        );
        let st_reinhard = sess.take_status_if_dirty().expect("hdr_tone_map change marks dirty");
        assert_eq!(
            st_reinhard.hdr_tone_map,
            versyxdesk_core::desktop::hdr::HdrToneMapOperator::Reinhard
        );
        assert!(st_reinhard.hdr_active);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn live_windows_mf_h264_encode_decode_loopback_verifies_pixel_fidelity() {
        let host_caps = probe_host_video_capabilities();
        let client_caps = probe_client_video_capabilities();
        if !host_caps.h264_supported() || !client_caps.h264_decoder {
            // Minimal headless Windows Server Core images without MF H.264 MFTs skip cleanly.
            return;
        }

        let w = 320u32;
        let h = 180u32;
        let stride = (w as usize) * 4;
        // Solid teal desktop BGRA (#20B0D0 -> B=0xD0, G=0xB0, R=0x20)
        let mut bgra = vec![0u8; stride * (h as usize)];
        for px in bgra.as_chunks_mut::<4>().0 {
            px[0] = 0xD0;
            px[1] = 0xB0;
            px[2] = 0x20;
            px[3] = 0xFF;
        }

        // Prefer built-in SW H.264 if available for deterministic headless CI execution, else HW.
        let candidate = if host_caps.h264_sw {
            VideoEncoderCandidate::H264Sw
        } else {
            VideoEncoderCandidate::H264Hw
        };
        let mut enc = match MfVideoEncoder::new(candidate, w, h, 30, 4_000) {
            Ok(e) => e,
            Err(_) if candidate == VideoEncoderCandidate::H264Sw && host_caps.h264_hw => {
                MfVideoEncoder::new(VideoEncoderCandidate::H264Hw, w, h, 30, 4_000)
                    .expect("H264 HW fallback encoder")
            }
            Err(err) => panic!("Failed initializing Media Foundation H.264 encoder: {err}"),
        };
        let mut dec = MfVideoDecoder::new(ActiveVideoCodec::H264, w, h)
            .expect("Media Foundation H.264 decoder");

        let mut decoded_rgba = Vec::new();
        let mut got_decoded = false;
        for i in 0..12 {
            let units = enc
                .encode_bgra(&bgra, stride, w, h, i == 0)
                .expect("encode H.264 frame");
            for unit in units {
                assert!(!unit.data.is_empty());
                if let Some(meta) = dec
                    .decode_access_unit(&unit.data, w, h, &mut decoded_rgba)
                    .expect("decode H.264 frame")
                {
                    assert_eq!((meta.width, meta.height), (w, h));
                    got_decoded = true;
                    break;
                }
            }
            if got_decoded {
                break;
            }
        }
        assert!(got_decoded, "H.264 loopback should decode at least one frame within 12 inputs");
        assert_eq!(decoded_rgba.len(), (w * h * 4) as usize);

        // Verify center pixel matches target teal (#20, #B0, #D0) within lossy H.264 quantization tolerance
        let center = ((h as usize / 2) * (w as usize) + (w as usize / 2)) * 4;
        let (r, g, b, a) = (
            decoded_rgba[center],
            decoded_rgba[center + 1],
            decoded_rgba[center + 2],
            decoded_rgba[center + 3],
        );
        assert!(
            r.abs_diff(0x20) <= 18
                && g.abs_diff(0xB0) <= 18
                && b.abs_diff(0xD0) <= 18
                && a == 0xFF,
            "decoded center pixel ({r},{g},{b},{a}) drifted too far from expected (32,176,208,255)"
        );

        // If a hardware H.264 GPU encoder MFT (NVENC / QSV / AMF async MFT) is present on this
        // host, also verify multi-frame async HW encoding succeeds cleanly without MF_E_NOTACCEPTING.
        if host_caps.h264_hw
            && let Ok(mut hw_enc) = MfVideoEncoder::new(VideoEncoderCandidate::H264Hw, w, h, 30, 4_000)
        {
            let mut hw_dec = MfVideoDecoder::new(ActiveVideoCodec::H264, w, h)
                .expect("Media Foundation H.264 decoder for HW loopback");
            let mut hw_rgba = Vec::new();
            let mut hw_decoded_count = 0usize;
            for i in 0..16 {
                let units = hw_enc
                    .encode_bgra(&bgra, stride, w, h, i == 0)
                    .expect("HW H.264 async encode must not return MF_E_NOTACCEPTING");
                for unit in units {
                    if let Some(meta) = hw_dec
                        .decode_access_unit(&unit.data, w, h, &mut hw_rgba)
                        .expect("decode HW H.264 frame")
                    {
                        assert_eq!((meta.width, meta.height), (w, h));
                        hw_decoded_count += 1;
                    }
                }
            }
            assert!(
                hw_decoded_count >= 4,
                "HW H.264 async MFT should decode multiple frames cleanly (got {hw_decoded_count})"
            );
        }
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn live_windows_zero_copy_gpu_h264_encode_decode_loopback_verifies_bt709_fidelity() {
        use windows::Win32::Foundation::HMODULE;
        use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
        use windows::Win32::Graphics::Direct3D11::{
            D3D11_BIND_SHADER_RESOURCE, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_SDK_VERSION, D3D11_SUBRESOURCE_DATA,
            D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11CreateDevice,
        };
        use windows::Win32::Graphics::Dxgi::Common::{
            DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
        };

        let host_caps = probe_host_video_capabilities();
        let client_caps = probe_client_video_capabilities();
        if !host_caps.h264_hw || !client_caps.h264_decoder {
            return;
        }
        let mut dev_opt = None;
        let mut ctx_opt = None;
        if unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut dev_opt),
                None,
                Some(&mut ctx_opt),
            )
        }
        .is_err()
        {
            return;
        }
        let (Some(device), Some(context)) = (dev_opt, ctx_opt) else {
            return;
        };
        crate::d3d11_video::enable_d3d11_multithread(&device, &context);

        let w = 320u32;
        let h = 180u32;
        let stride = (w as usize) * 4;
        // Solid teal BGRA (#20B0D0 -> B=0xD0, G=0xB0, R=0x20)
        let mut bgra = vec![0u8; stride * (h as usize)];
        for px in bgra.as_chunks_mut::<4>().0 {
            px[0] = 0xD0;
            px[1] = 0xB0;
            px[2] = 0x20;
            px[3] = 0xFF;
        }
        let tex_desc = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let init_data = D3D11_SUBRESOURCE_DATA {
            pSysMem: bgra.as_ptr().cast(),
            SysMemPitch: stride as u32,
            SysMemSlicePitch: 0,
        };
        let mut src_tex_opt = None;
        unsafe {
            device
                .CreateTexture2D(&tex_desc, Some(&init_data), Some(&mut src_tex_opt))
                .expect("CreateTexture2D(src BGRA)");
        }
        let src_tex = src_tex_opt.expect("src BGRA texture non-null");

        let mut enc = match MfVideoEncoder::new_with_d3d11(
            VideoEncoderCandidate::H264Hw,
            w,
            h,
            30,
            4_000,
            VIDEO_MIN_KEYFRAME_INTERVAL_SECS,
            Some((device, context)),
        ) {
            Ok(e) => e,
            Err(_) => return,
        };
        if !enc.is_zero_copy_gpu() {
            // Adapter's H.264 HW MFT declined D3D11 zero-copy; skip gracefully.
            return;
        }

        let mut dec = MfVideoDecoder::new(ActiveVideoCodec::H264, w, h)
            .expect("Media Foundation H.264 decoder");
        let mut decoded_rgba = Vec::new();
        let mut decoded_frames = 0usize;
        for i in 0..16 {
            let units = enc
                .encode_d3d11_texture(&src_tex, w, h, i == 0)
                .expect("Zero-copy GPU H.264 encode");
            for unit in units {
                if let Some(meta) = dec
                    .decode_access_unit(&unit.data, w, h, &mut decoded_rgba)
                    .expect("Decode zero-copy H.264 unit")
                {
                    assert_eq!((meta.width, meta.height), (w, h));
                    decoded_frames += 1;
                }
            }
        }
        assert!(
            decoded_frames >= 4,
            "Zero-copy GPU H.264 pipeline should decode >=4 frames cleanly (got {decoded_frames})"
        );
        let center = ((h as usize / 2) * (w as usize) + (w as usize / 2)) * 4;
        let (r, g, b, a) = (
            decoded_rgba[center],
            decoded_rgba[center + 1],
            decoded_rgba[center + 2],
            decoded_rgba[center + 3],
        );
        assert!(
            r.abs_diff(0x20) <= 20
                && g.abs_diff(0xB0) <= 20
                && b.abs_diff(0xD0) <= 20
                && a == 0xFF,
            "Zero-copy GPU decoded center pixel ({r},{g},{b},{a}) drifted too far from (32,176,208,255)"
        );
    }

    #[test]
    fn host_video_session_retries_transient_hw_stall_once_and_recovers_on_reset() {
        let caps = HostVideoCapabilities {
            h264_hw: true,
            h264_sw: true,
            hevc_hw: true,
            h264_hw_name: Some("Mock H.264 HW".into()),
            h264_sw_name: Some("Mock H.264 SW".into()),
            hevc_hw_name: Some("Mock HEVC HW".into()),
        };
        let mut sess = HostVideoSession::new(caps, true, true, 60);
        assert_eq!(sess.current_candidate(), VideoEncoderCandidate::HevcHw);

        // 1. First transient HW stall resets in-place without stepping down.
        assert_eq!(
            sess.record_runtime_encode_failure("HEVC runtime error".into()),
            RuntimeFallbackAction::RetrySameCandidate
        );
        assert_eq!(sess.current_candidate(), VideoEncoderCandidate::HevcHw);

        // 2. Sustained healthy encoding (>= 5s) replenishes transient retry credit.
        let t0 = Instant::now();
        sess.record_encode_success(t0);
        sess.record_encode_success(t0 + TRANSIENT_HW_HEALTHY_WINDOW + Duration::from_millis(50));
        assert_eq!(
            sess.record_runtime_encode_failure("HEVC runtime error 2".into()),
            RuntimeFallbackAction::RetrySameCandidate
        );
        assert_eq!(sess.current_candidate(), VideoEncoderCandidate::HevcHw);

        // 3. Immediate second consecutive stall steps down to H264Hw and marks runtime fallback.
        assert_eq!(
            sess.record_runtime_encode_failure("HEVC persistent runtime error".into()),
            RuntimeFallbackAction::StepDown
        );
        assert_eq!(sess.current_candidate(), VideoEncoderCandidate::H264Hw);
        assert!(sess.runtime_fallback_active);

        // 4. Full reset_encoder() (e.g. desktop switch / mode change) recovers back to HevcHw.
        sess.reset_encoder();
        assert_eq!(sess.current_candidate(), VideoEncoderCandidate::HevcHw);
        assert!(!sess.runtime_fallback_active);

        // 5. Init-time fallback (not runtime_fallback_active) stays sticky across reset_encoder().
        sess.step_down_fallback("HEVC init unavailable".into());
        assert_eq!(sess.current_candidate(), VideoEncoderCandidate::H264Hw);
        sess.reset_encoder();
        assert_eq!(sess.current_candidate(), VideoEncoderCandidate::H264Hw);
    }

    #[test]
    fn host_video_session_pending_keyframe_clears_when_force_keyframe_is_true_and_never_latches_in_tiles()
    {
        use versyxdesk_core::desktop::native_proto::VideoCodecMode;

        // 1. Tiles-only session must never report a pending video keyframe.
        let tiles_only = HostVideoSession::new(HostVideoCapabilities::default(), false, false, 60);
        assert!(!tiles_only.is_video_active());
        assert!(!tiles_only.has_pending_keyframe());

        // 2. Active video session starts with pending_keyframe = true, and passing force_kf = true
        //    (matching `main.rs`: `keyframe_flag.swap(false) || video_session.has_pending_keyframe()`)
        //    MUST still consume/clear `pending_keyframe` rather than short-circuiting.
        let caps = HostVideoCapabilities {
            h264_hw: true,
            h264_sw: true,
            hevc_hw: true,
            h264_hw_name: Some("Mock H.264 HW".into()),
            h264_sw_name: Some("Mock H.264 SW".into()),
            hevc_hw_name: Some("Mock HEVC HW".into()),
        };
        let mut sess = HostVideoSession::new(caps, true, true, 60);
        assert!(sess.has_pending_keyframe());
        assert!(sess.consume_pending_keyframe(true));
        assert!(
            !sess.has_pending_keyframe(),
            "pending_keyframe must be cleared even when force_keyframe is true"
        );
        assert!(!sess.consume_pending_keyframe(false));

        // 3. Reconfiguring into Tiles clears pending_keyframe so Tiles mode never forces every tick.
        sess.reset_encoder();
        assert!(sess.has_pending_keyframe());
        assert!(sess.reconfigure(VideoCodecConfigPayload {
            mode: VideoCodecMode::Tiles,
            max_bitrate_kbps: 0,
            lossless_text_refinement: true,
            ..Default::default()
        }));
        assert!(!sess.is_video_active());
        assert!(!sess.has_pending_keyframe());

        // 4. Stepping all the way down to Tiles also clears pending_keyframe.
        assert!(sess.reconfigure(VideoCodecConfigPayload {
            mode: VideoCodecMode::H264,
            max_bitrate_kbps: 8_000,
            lossless_text_refinement: false,
            ..Default::default()
        }));
        assert!(sess.has_pending_keyframe());
        sess.step_down_fallback("H264 HW failed".into());
        assert_eq!(sess.current_candidate(), VideoEncoderCandidate::H264Sw);
        assert!(sess.has_pending_keyframe());
        sess.step_down_fallback("H264 SW failed".into());
        assert_eq!(sess.current_candidate(), VideoEncoderCandidate::Tiles);
        assert!(!sess.has_pending_keyframe());
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn live_windows_host_video_session_clears_pending_keyframe_and_emits_pframes() {
        use versyxdesk_core::desktop::native_proto::VideoCodecMode;
        use windows::Win32::Foundation::HMODULE;
        use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
        use windows::Win32::Graphics::Direct3D11::{
            D3D11_BIND_SHADER_RESOURCE, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_SDK_VERSION, D3D11_SUBRESOURCE_DATA,
            D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11CreateDevice,
        };
        use windows::Win32::Graphics::Dxgi::Common::{
            DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
        };

        let host_caps = probe_host_video_capabilities().clone();
        if !host_caps.h264_supported() && !host_caps.hevc_supported() {
            return;
        }

        let w = 320u32;
        let h = 180u32;
        let stride = (w as usize) * 4;
        let mut bgra = vec![0u8; stride * (h as usize)];
        for (idx, px) in bgra.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            px[0] = (idx & 0xFF) as u8;
            px[1] = ((idx >> 4) & 0xFF) as u8;
            px[2] = 0x40;
            px[3] = 0xFF;
        }

        // 1. CPU BGRA encode path (simulating main.rs `force_kf = session.has_pending_keyframe()`):
        let mut cpu_sess = HostVideoSession::new(host_caps.clone(), true, true, 30);
        if host_caps.h264_supported() {
            let _ = cpu_sess.reconfigure(VideoCodecConfigPayload {
                mode: VideoCodecMode::H264,
                max_bitrate_kbps: 4_000,
                lossless_text_refinement: false,
                ..Default::default()
            });
        }
        assert!(cpu_sess.has_pending_keyframe());

        let mut total_units = 0usize;
        let mut p_frames = 0usize;
        for i in 0..16 {
            let force_kf = cpu_sess.has_pending_keyframe();
            if i == 0 {
                assert!(force_kf, "first tick must request initial keyframe");
            } else {
                assert!(
                    !force_kf,
                    "pending_keyframe must stay cleared after frame 0 (tick {i})"
                );
            }
            if let Some((_, units)) =
                cpu_sess.encode_frame_with_fallback_d3d11(&bgra, stride, w, h, force_kf, None)
            {
                for u in units {
                    total_units += 1;
                    if !u.is_keyframe {
                        p_frames += 1;
                    }
                }
            }
            if i == 0 {
                assert!(
                    !cpu_sess.has_pending_keyframe(),
                    "encode_frame_with_fallback_d3d11 must clear pending_keyframe even when force_kf == true"
                );
            }
        }
        if let Some((_, _, _, drained)) = cpu_sess.drain_pending_outputs() {
            for u in drained {
                total_units += 1;
                if !u.is_keyframe {
                    p_frames += 1;
                }
            }
        }
        assert!(
            total_units >= 4 && p_frames >= 1,
            "CPU video session must emit normal P-frames after initial IDR (total={total_units}, p_frames={p_frames})"
        );

        // 2. Zero-copy GPU encode path (when a hardware D3D11 video adapter + HW encoder exist):
        if !host_caps.h264_hw && !host_caps.hevc_hw {
            return;
        }
        let mut dev_opt = None;
        let mut ctx_opt = None;
        if unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut dev_opt),
                None,
                Some(&mut ctx_opt),
            )
        }
        .is_err()
        {
            return;
        }
        let (Some(device), Some(context)) = (dev_opt, ctx_opt) else {
            return;
        };
        crate::d3d11_video::enable_d3d11_multithread(&device, &context);
        let tex_desc = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let init_data = D3D11_SUBRESOURCE_DATA {
            pSysMem: bgra.as_ptr().cast(),
            SysMemPitch: stride as u32,
            SysMemSlicePitch: 0,
        };
        let mut src_tex_opt = None;
        if unsafe { device.CreateTexture2D(&tex_desc, Some(&init_data), Some(&mut src_tex_opt)) }
            .is_err()
        {
            return;
        }
        let Some(src_tex) = src_tex_opt else {
            return;
        };

        let d3d11_pair = (device, context);
        let mut gpu_sess = HostVideoSession::new(host_caps, true, true, 30);
        assert!(gpu_sess.has_pending_keyframe());
        let mut gpu_total = 0usize;
        let mut gpu_p_frames = 0usize;
        for i in 0..16 {
            let force_kf = gpu_sess.has_pending_keyframe();
            if i == 0 {
                assert!(force_kf);
            } else {
                assert!(
                    !force_kf,
                    "GPU pending_keyframe must stay cleared after frame 0 (tick {i})"
                );
            }
            match gpu_sess.encode_gpu_texture_with_fallback(&src_tex, w, h, force_kf, &d3d11_pair) {
                Ok(Some((_, units))) => {
                    for u in units {
                        gpu_total += 1;
                        if !u.is_keyframe {
                            gpu_p_frames += 1;
                        }
                    }
                }
                Ok(None) => {}
                Err(()) => {
                    if let Some((_, units)) = gpu_sess.encode_frame_with_fallback_d3d11(
                        &bgra,
                        stride,
                        w,
                        h,
                        force_kf,
                        Some(&d3d11_pair),
                    ) {
                        for u in units {
                            gpu_total += 1;
                            if !u.is_keyframe {
                                gpu_p_frames += 1;
                            }
                        }
                    }
                }
            }
            if i == 0 {
                assert!(
                    !gpu_sess.has_pending_keyframe(),
                    "encode_gpu_texture_with_fallback must clear pending_keyframe even when force_kf == true"
                );
            }
        }
        if let Some((_, _, _, drained)) = gpu_sess.drain_pending_outputs() {
            for u in drained {
                gpu_total += 1;
                if !u.is_keyframe {
                    gpu_p_frames += 1;
                }
            }
        }
        assert!(
            gpu_total >= 4 && gpu_p_frames >= 1,
            "Zero-copy GPU video session must emit normal P-frames after initial IDR (total={gpu_total}, p_frames={gpu_p_frames})"
        );
    }

    #[test]
    fn cellular_abr_supports_300kbps_floor_fine_steps_and_preserves_desktop_defaults() {
        let t0 = Instant::now();

        // 1. Desktop defaults are completely unchanged (1,500 kbps floor, 70% startup).
        let desktop = AbrController::new(10_000);
        assert_eq!(desktop.min_kbps(), VIDEO_MIN_BITRATE_KBPS);
        assert_eq!(desktop.current_kbps(), 7_000);

        // 2. Cellular profile starts at 55% of ceiling and backs off down to 300 kbps.
        let mut cell = AbrController::new_with_bounds(VIDEO_CELLULAR_MIN_BITRATE_KBPS, 1_000, true);
        assert_eq!(cell.min_kbps(), VIDEO_CELLULAR_MIN_BITRATE_KBPS);
        assert_eq!(cell.current_kbps(), 550);

        let mut now = t0;
        for _ in 0..8 {
            now += ABR_DROP_BACKOFF_MIN_INTERVAL;
            let _ = cell.evaluate(now, 250, 1, 1_000);
        }
        assert_eq!(cell.current_kbps(), VIDEO_CELLULAR_MIN_BITRATE_KBPS);

        // 3. Recovery ramps cleanly in 100 kbps fine steps below 1,500 kbps once EWMA settles.
        for _ in 0..12 {
            now += ABR_EVAL_INTERVAL;
            let _ = cell.evaluate(now, 15, 0, 1_000);
        }
        assert!(
            cell.current_kbps() > VIDEO_CELLULAR_MIN_BITRATE_KBPS && cell.current_kbps() <= 1_000,
            "cellular ABR should recover smoothly from 300 kbps: got {}",
            cell.current_kbps()
        );
    }

    #[test]
    fn cellular_fps_tiering_enforces_hysteresis_and_leaves_desktop_unchanged() {
        // Hysteresis checks around 600 / 1000 / 2000 kbps thresholds.
        assert_eq!(compute_cellular_fps_tier(500, 60, 60), 15);
        // Upward hysteresis: 650 kbps stays at 15 until >= 750 kbps.
        assert_eq!(compute_cellular_fps_tier(650, 15, 60), 15);
        assert_eq!(compute_cellular_fps_tier(750, 15, 60), 24);
        // Upward hysteresis: 1050 kbps stays at 24 until >= 1150 kbps.
        assert_eq!(compute_cellular_fps_tier(1_050, 24, 60), 24);
        assert_eq!(compute_cellular_fps_tier(1_150, 24, 60), 30);
        // Upward hysteresis: 2050 kbps stays at 30 until >= 2150 kbps.
        assert_eq!(compute_cellular_fps_tier(2_050, 30, 60), 30);
        assert_eq!(compute_cellular_fps_tier(2_150, 30, 60), 60);
        // Ceiling cap respected.
        assert_eq!(compute_cellular_fps_tier(5_000, 30, 30), 30);

        // Session-level test: desktop default keeps exact 60 FPS & omits cellular status fields.
        let caps = HostVideoCapabilities {
            h264_hw: true,
            h264_sw: true,
            hevc_hw: false,
            h264_hw_name: Some("Mock H264".into()),
            h264_sw_name: Some("Mock SW".into()),
            hevc_hw_name: None,
        };
        let mut sess = HostVideoSession::new(caps, true, false, 60);
        assert_eq!(sess.effective_target_fps(), 60);
        assert_eq!(sess.lossless_refinement_debounce(), LOSSLESS_REFINEMENT_DEBOUNCE);
        let desktop_st = sess.take_status_if_dirty().expect("initial desktop status");
        assert_eq!(desktop_st.min_bitrate_kbps, 0);
        assert_eq!(desktop_st.effective_fps, 0);
        assert!(!desktop_st.low_bandwidth_profile);

        // Reconfigure into cellular profile -> debounce 1,500 ms, capped FPS, status reports bounds.
        let _ = sess.reconfigure(VideoCodecConfigPayload {
            mode: versyxdesk_core::desktop::native_proto::VideoCodecMode::Auto,
            max_bitrate_kbps: 900,
            min_bitrate_kbps: 300,
            max_fps: 30,
            keyframe_interval_secs: 4,
            low_bandwidth_profile: true,
            lossless_text_refinement: true,
            hdr_tone_map: Default::default(),
        });
        assert_eq!(
            sess.lossless_refinement_debounce(),
            LOSSLESS_REFINEMENT_DEBOUNCE_CELLULAR
        );
        // 55% of 900 = 495 kbps -> 15 FPS tier.
        assert_eq!(sess.target_bitrate_kbps(), 495);
        assert_eq!(sess.effective_target_fps(), 15);
        let cell_st = sess.take_status_if_dirty().expect("cellular status");
        assert_eq!(cell_st.min_bitrate_kbps, 300);
        assert_eq!(cell_st.effective_fps, 15);
        assert!(cell_st.low_bandwidth_profile);

        // Changing explicit `max_fps` forces clean encoder re-init & keyframe; unchanged desktop
        // `max_fps == 0` never triggers spurious re-init.
        assert!(sess.reconfigure(VideoCodecConfigPayload {
            mode: versyxdesk_core::desktop::native_proto::VideoCodecMode::Auto,
            max_bitrate_kbps: 900,
            min_bitrate_kbps: 300,
            max_fps: 24,
            keyframe_interval_secs: 4,
            low_bandwidth_profile: true,
            lossless_text_refinement: true,
            hdr_tone_map: Default::default(),
        }));
        assert!(sess.has_pending_keyframe());

        // Verify MF rate-control scaling (eff < mft, eff == mft, AND eff > mft), GOP frames, and
        // strictly monotonic sample timestamps across dynamic FPS tier transitions.
        assert_eq!(compute_mf_rate_control_bitrate_bps(10_000, 60, 60), 10_000_000);
        assert_eq!(compute_mf_rate_control_bitrate_bps(600, 30, 15), 1_200_000);
        assert_eq!(compute_mf_rate_control_bitrate_bps(4_000, 30, 60), 2_000_000);
        assert_eq!(compute_mf_rate_control_bitrate_bps(800, 15, 60), 300_000);
        assert_eq!(compute_gop_frames(15, 4), 60);
        assert_eq!(compute_gop_frames(60, 2), 120);

        // Verify upward cellular recovery: encoder negotiates ceiling (30 FPS) even when starting
        // congested at 15 FPS, and recovers smoothly up through 24 -> 30 FPS under healthy RTT.
        let mut recovery_sess = HostVideoSession::new(
            HostVideoCapabilities {
                h264_hw: true,
                h264_sw: true,
                hevc_hw: false,
                h264_hw_name: Some("Mock H264".into()),
                h264_sw_name: Some("Mock SW".into()),
                hevc_hw_name: None,
            },
            true,
            false,
            60,
        );
        let _ = recovery_sess.reconfigure(VideoCodecConfigPayload {
            mode: versyxdesk_core::desktop::native_proto::VideoCodecMode::Auto,
            max_bitrate_kbps: 2_500,
            min_bitrate_kbps: 300,
            max_fps: 30,
            keyframe_interval_secs: 4,
            low_bandwidth_profile: true,
            lossless_text_refinement: true,
            hdr_tone_map: Default::default(),
        });
        assert_eq!(recovery_sess.fps_ceiling(), 30);
        // Push down to congested 15 FPS tier first.
        let mut now = Instant::now();
        for _ in 0..8 {
            now += ABR_DROP_BACKOFF_MIN_INTERVAL;
            recovery_sess.tick_abr(now, 220, 1);
        }
        assert_eq!(recovery_sess.effective_target_fps(), 15);
        assert_eq!(recovery_sess.fps_ceiling(), 30);
        // Healthy 5G/Wi-Fi recovery climbs cleanly back to ceiling (30 FPS, never exceeding ceiling).
        for _ in 0..40 {
            now += ABR_EVAL_INTERVAL;
            recovery_sess.tick_abr(now, 12, 0);
        }
        assert_eq!(recovery_sess.effective_target_fps(), 30);

        let mut next_ts = 0i64;
        let mut prev_ts = -1i64;
        for fps in [60u32, 60, 30, 15, 15, 24, 60] {
            let (ts, dur) = advance_sample_timestamp_100ns(&mut next_ts, fps);
            assert!(ts > prev_ts, "timestamps must stay strictly monotonic across FPS shifts");
            assert_eq!(dur, 10_000_000i64 / i64::from(fps));
            prev_ts = ts;
        }
    }

    #[test]
    fn tick_abr_with_quic_backs_off_on_loss_and_inflates_queue_rtt() {
        let mut sess = HostVideoSession::new(
            HostVideoCapabilities {
                h264_hw: true,
                h264_sw: true,
                hevc_hw: false,
                h264_hw_name: Some("Mock H264".into()),
                h264_sw_name: Some("Mock SW".into()),
                hevc_hw_name: None,
            },
            true,
            false,
            60,
        );
        let initial_kbps = sess.target_bitrate_kbps();
        let mut now = Instant::now();
        // Establish healthy baseline RTT via QUIC path observation (12 ms, 0 loss).
        now += ABR_EVAL_INTERVAL;
        sess.tick_abr_with_quic(
            now,
            10,
            0,
            Some(QuicPathAbrObservation {
                rtt_ms: 12,
                min_rtt_ms: 12,
                lost_packets_delta: 0,
                congestion_events_delta: 0,
                bdp_ceiling_kbps: None,
            }),
        );
        // Sudden QUIC packet loss & congestion events must trigger immediate bitrate drop even
        // when writer flush latency is 0 ms (UDP datagrams / fast kernel socket).
        now += ABR_DROP_BACKOFF_MIN_INTERVAL;
        sess.tick_abr_with_quic(
            now,
            0,
            0,
            Some(QuicPathAbrObservation {
                rtt_ms: 18,
                min_rtt_ms: 12,
                lost_packets_delta: 6,
                congestion_events_delta: 1,
                bdp_ceiling_kbps: None,
            }),
        );
        assert!(
            sess.target_bitrate_kbps() < initial_kbps,
            "QUIC packet loss must cut target bitrate (before={initial_kbps}, after={})",
            sess.target_bitrate_kbps()
        );
        let after_loss = sess.target_bitrate_kbps();

        // Sustained QUIC queuing delay jump (min_rtt 12 ms -> current 85 ms, delta +73 ms ->
        // 2x weighted 146 ms) must step down bitrate over two ABR_EVAL_INTERVAL evaluations.
        for _ in 0..2 {
            now += ABR_EVAL_INTERVAL;
            sess.tick_abr_with_quic(
                now,
                0,
                0,
                Some(QuicPathAbrObservation {
                    rtt_ms: 85,
                    min_rtt_ms: 12,
                    lost_packets_delta: 0,
                    congestion_events_delta: 0,
                    bdp_ceiling_kbps: None,
                }),
            );
        }
        assert!(
            sess.target_bitrate_kbps() < after_loss,
            "QUIC queuing RTT inflation must step down bitrate (before={after_loss}, after={})",
            sess.target_bitrate_kbps()
        );
    }
}
