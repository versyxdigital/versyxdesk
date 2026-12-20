use crate::SharedHostState;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use tokio::sync::watch;
use versyxdesk_core::desktop::audio::{
    AUDIO_CHANNELS, AUDIO_FRAME_DURATION_MS, AUDIO_FRAME_INTERLEAVED_SAMPLES, AUDIO_SAMPLE_RATE,
    LinearStereoResampler, NativeAudioEncoder, decode_pcm_bytes_to_f32, is_block_silent,
    mix_to_stereo_f32,
};
use versyxdesk_core::desktop::native_proto::{AudioCodec, NativeAudioFrame};

/// Number of consecutive silent 20 ms frames transmitted before entering DTX silence suppression
/// (10 frames = 200 ms tail so natural reverb/decay fades smoothly without abrupt clipping).
const SILENCE_TAIL_FRAMES: u32 = 10;

/// Cap pending capture backlog (~200 ms of 48 kHz stereo audio) to prevent latency accumulation.
const MAX_PENDING_STEREO_SAMPLES: usize = AUDIO_FRAME_INTERLEAVED_SAMPLES * 10;

/// Poll interval while WASAPI loopback capture is actively streaming.
const CAPTURE_POLL_INTERVAL: Duration = Duration::from_millis(8);

/// Interval for checking whether the Windows default render endpoint changed (e.g. speakers -> headset).
const DEFAULT_DEVICE_CHECK_INTERVAL: Duration = Duration::from_secs(1);

/// Dry-poll duration before flushing partial `<20 ms` capture residue and entering DTX silence.
const DRY_POLL_SILENCE_DURATION: Duration =
    Duration::from_millis((AUDIO_FRAME_DURATION_MS as u64) * (SILENCE_TAIL_FRAMES as u64));

/// Pure DTX silence-suppression and monotonic timestamp tracker for 20 ms host audio frames.
#[derive(Debug)]
struct DtxSilenceState {
    silent_frames_run: u32,
    in_dtx_silence: bool,
    last_ts_ms: Option<u32>,
    ts_discontinuous: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FrameDecision {
    should_emit: bool,
    reset_encoder: bool,
    timestamp_ms: u32,
}

impl DtxSilenceState {
    fn new() -> Self {
        Self {
            silent_frames_run: 0,
            in_dtx_silence: false,
            last_ts_ms: None,
            ts_discontinuous: true,
        }
    }

    /// Marks the stream as having entered dry-poll silence (e.g. no WASAPI render packets for 200 ms).
    /// Also saturates `silent_frames_run` so leading silent packets when playback resumes are not emitted.
    fn enter_dry_silence(&mut self) {
        self.in_dtx_silence = true;
        self.silent_frames_run = SILENCE_TAIL_FRAMES;
        self.ts_discontinuous = true;
    }

    /// Marks a stream restart / device hot-swap so timestamps resync cleanly to wall-clock elapsed.
    fn mark_restart(&mut self) {
        self.ts_discontinuous = true;
    }

    /// Evaluates one 20 ms frame against DTX rules and computes its monotonic wrapping `timestamp_ms`.
    fn on_frame(&mut self, is_silent: bool, elapsed_ms_u128: u128) -> FrameDecision {
        let mut reset_encoder = false;
        if is_silent {
            self.silent_frames_run = self.silent_frames_run.saturating_add(1);
            if self.silent_frames_run > SILENCE_TAIL_FRAMES {
                self.in_dtx_silence = true;
                self.ts_discontinuous = true;
                return FrameDecision {
                    should_emit: false,
                    reset_encoder: false,
                    timestamp_ms: 0,
                };
            }
        } else {
            if self.in_dtx_silence {
                reset_encoder = true;
                self.in_dtx_silence = false;
            }
            self.silent_frames_run = 0;
        }

        let wall_ms = (elapsed_ms_u128 & 0xFFFF_FFFF) as u32;
        let timestamp_ms = match self.last_ts_ms {
            None => wall_ms,
            Some(prev) if self.ts_discontinuous => {
                // Keep timestamps strictly monotonic across DTX gaps and device hot-swaps.
                let min_next = prev.wrapping_add(AUDIO_FRAME_DURATION_MS);
                if wall_ms.wrapping_sub(min_next) < (u32::MAX / 2) {
                    wall_ms
                } else {
                    min_next
                }
            }
            Some(prev) => prev.wrapping_add(AUDIO_FRAME_DURATION_MS),
        };
        self.last_ts_ms = Some(timestamp_ms);
        self.ts_discontinuous = false;

        FrameDecision {
            should_emit: true,
            reset_encoder,
            timestamp_ms,
        }
    }
}

/// Validates a device's native mix format before opening the software-conversion fallback stream,
/// ensuring `decode_pcm_bytes_to_f32` and `mix_to_stereo_f32` can decode every packet cleanly.
fn validate_fallback_pcm_format(
    sample_rate: u32,
    channels: usize,
    bits_per_sample: u16,
    is_float: bool,
    block_align: usize,
) -> Result<(), String> {
    if sample_rate == 0 || channels == 0 || block_align == 0 {
        return Err(format!(
            "Invalid WASAPI mix format ({sample_rate} Hz, {channels} ch, align {block_align})"
        ));
    }
    let supported = matches!(
        (is_float, bits_per_sample),
        (true, 32) | (false, 16) | (false, 24) | (false, 32)
    );
    if !supported {
        return Err(format!(
            "Unsupported WASAPI fallback PCM format: {bits_per_sample}-bit {}",
            if is_float { "float" } else { "int" }
        ));
    }
    let expected_align = channels
        .checked_mul(usize::from(bits_per_sample / 8))
        .ok_or_else(|| "WASAPI block_align overflow".to_string())?;
    if block_align != expected_align {
        return Err(format!(
            "Unexpected WASAPI block_align {block_align} (expected {expected_align} for {channels} ch × {bits_per_sample}-bit)"
        ));
    }
    Ok(())
}

/// Spawns the single shared host audio capture thread (`versyxdesk-host-audio`).
///
/// Invariants:
/// - Sleeps cleanly on a `Condvar` (`0.0%` CPU, 0 wakeups/sec, zero open WASAPI handles) whenever
///   zero clients request audio OR `shared.allow_audio` is `false`.
/// - Captures system render output only (`AUDCLNT_STREAMFLAGS_LOOPBACK`), never microphone input.
/// - Works in both standalone user mode and `SYSTEM` Service Session-1 worker mode.
/// - Recovers cleanly from default-device hot-swaps, device invalidation, and headless hosts with
///   no audio endpoints without disturbing DXGI video capture or input injection.
pub fn spawn_host_audio_thread(shared: Arc<SharedHostState>, shutdown_rx: watch::Receiver<bool>) {
    let _ = std::thread::Builder::new()
        .name("versyxdesk-host-audio".into())
        .spawn(move || {
            run_audio_capture_supervisor(shared, shutdown_rx);
        });
}

fn should_capture_audio(shared: &SharedHostState, shutdown_rx: &watch::Receiver<bool>) -> bool {
    !*shutdown_rx.borrow()
        && shared.allow_audio.load(Ordering::Acquire)
        && shared.audio_listeners.load(Ordering::Acquire) > 0
}

fn wait_until_active_or_shutdown(
    shared: &SharedHostState,
    shutdown_rx: &watch::Receiver<bool>,
) -> bool {
    let (lock, cvar) = &*shared.audio_wake;
    let Ok(mut guard) = lock.lock() else {
        return false;
    };
    while !*shutdown_rx.borrow() && !should_capture_audio(shared, shutdown_rx) {
        // Every mutator (`set_allow_audio`, `AudioListenerGuard`, `request_shutdown`) acquires
        // `audio_wake`'s mutex and calls `notify_all()`, giving strictly 0 wakeups/sec when idle.
        match cvar.wait(guard) {
            Ok(next_guard) => guard = next_guard,
            Err(_) => return false,
        }
    }
    !*shutdown_rx.borrow()
}

fn interruptible_backoff(
    shared: &SharedHostState,
    shutdown_rx: &watch::Receiver<bool>,
    duration: Duration,
) {
    let (lock, cvar) = &*shared.audio_wake;
    if let Ok(guard) = lock.lock() {
        let _ = cvar.wait_timeout_while(guard, duration, |_| {
            should_capture_audio(shared, shutdown_rx)
        });
    } else {
        std::thread::sleep(duration);
    }
}

#[cfg(target_os = "windows")]
struct ComMtaGuard {
    initialized: bool,
}

#[cfg(target_os = "windows")]
impl ComMtaGuard {
    fn new() -> Self {
        let hr = wasapi::initialize_mta();
        let initialized = hr.is_ok();
        if !initialized {
            tracing::warn!("Host audio thread COM MTA initialization returned {hr:?}");
        }
        Self { initialized }
    }
}

#[cfg(target_os = "windows")]
impl Drop for ComMtaGuard {
    fn drop(&mut self) {
        if self.initialized {
            // SAFETY: All WASAPI COM objects are scoped inside `capture_until_inactive_or_device_change`
            // and dropped before this guard exits `run_audio_capture_supervisor`.
            unsafe {
                wasapi::deinitialize();
            }
        }
    }
}

#[cfg(target_os = "windows")]
fn run_audio_capture_supervisor(shared: Arc<SharedHostState>, shutdown_rx: watch::Receiver<bool>) {
    let _com_guard = ComMtaGuard::new();

    let mut encoder = match NativeAudioEncoder::new() {
        Ok(enc) => enc,
        Err(err) => {
            tracing::error!("Failed initializing host Opus audio encoder: {err}");
            shared.publish_audio_capture_status(
                false,
                Some("Audio encoder initialization failed".into()),
            );
            return;
        }
    };

    let supervisor_start = Instant::now();
    let mut dtx = DtxSilenceState::new();
    let mut seq: u32 = 0;
    let mut backoff_ms: u64 = 500;
    let mut logged_unavailable = false;

    while !*shutdown_rx.borrow() {
        if !should_capture_audio(&shared, &shutdown_rx) {
            shared.publish_audio_capture_status(false, None);
            backoff_ms = 500;
            logged_unavailable = false;
            dtx.mark_restart();
            if !wait_until_active_or_shutdown(&shared, &shutdown_rx) {
                break;
            }
            continue;
        }

        match capture_until_inactive_or_device_change(
            &shared,
            &shutdown_rx,
            &mut encoder,
            &mut dtx,
            supervisor_start,
            &mut seq,
            &mut backoff_ms,
            &mut logged_unavailable,
        ) {
            Ok(()) => {
                backoff_ms = 500;
                logged_unavailable = false;
                dtx.mark_restart();
            }
            Err(err) => {
                shared.publish_audio_capture_status(
                    false,
                    Some("No active audio output device on host".into()),
                );
                if !logged_unavailable {
                    tracing::warn!("Host WASAPI loopback unavailable: {err}");
                    logged_unavailable = true;
                } else {
                    tracing::debug!("Host WASAPI loopback retry failed: {err}");
                }
                dtx.mark_restart();
                interruptible_backoff(&shared, &shutdown_rx, Duration::from_millis(backoff_ms));
                backoff_ms = (backoff_ms * 2).min(2_000);
            }
        }
    }

    shared.publish_audio_capture_status(false, None);
}

#[cfg(target_os = "windows")]
struct CaptureFormatMeta {
    sample_rate: u32,
    channels: usize,
    bits_per_sample: u16,
    is_float: bool,
    block_align: usize,
}

#[cfg(target_os = "windows")]
fn open_loopback_client(
    device: &wasapi::Device,
) -> Result<(wasapi::AudioClient, wasapi::AudioCaptureClient, CaptureFormatMeta), String> {
    // 40 ms shared-mode buffer (in 100 ns units) gives generous headroom without adding latency.
    const BUFFER_DURATION_HNS: i64 = 400_000;

    // 1. Preferred path: ask WASAPI shared engine to auto-convert directly to 48 kHz stereo f32.
    let desired = wasapi::WaveFormat::new(
        32,
        32,
        wasapi::SampleType::Float,
        AUDIO_SAMPLE_RATE as usize,
        AUDIO_CHANNELS as usize,
        None,
    );
    if let Ok(mut client) = device.get_iaudioclient()
        && client
            .initialize_client(
                &desired,
                wasapi::Direction::Capture,
                wasapi::StreamMode::PollingShared {
                    autoconvert: true,
                    buffer_duration_hns: BUFFER_DURATION_HNS,
                },
                None,
            )
            .is_ok()
        && let Ok(capture) = client.get_audiocaptureclient()
    {
        let meta = CaptureFormatMeta {
            sample_rate: AUDIO_SAMPLE_RATE,
            channels: AUDIO_CHANNELS as usize,
            bits_per_sample: 32,
            is_float: true,
            block_align: desired.get_blockalign() as usize,
        };
        return Ok((client, capture, meta));
    }

    // 2. Fallback path: open in device's native mix format and convert/resample in software.
    let mut client = device
        .get_iaudioclient()
        .map_err(|e| format!("get_iaudioclient failed: {e}"))?;
    let mix_fmt = client
        .get_mixformat()
        .map_err(|e| format!("get_mixformat failed: {e}"))?;
    let sample_rate = mix_fmt.get_samplespersec();
    let channels = mix_fmt.get_nchannels() as usize;
    let bits_per_sample = mix_fmt.get_bitspersample();
    let block_align = mix_fmt.get_blockalign() as usize;
    let is_float = match mix_fmt.get_subformat() {
        Ok(wasapi::SampleType::Float) => true,
        Ok(wasapi::SampleType::Int) => false,
        Err(e) => return Err(format!("Unsupported WASAPI mix subformat: {e}")),
    };

    validate_fallback_pcm_format(sample_rate, channels, bits_per_sample, is_float, block_align)?;

    client
        .initialize_client(
            &mix_fmt,
            wasapi::Direction::Capture,
            wasapi::StreamMode::PollingShared {
                autoconvert: false,
                buffer_duration_hns: BUFFER_DURATION_HNS,
            },
            None,
        )
        .map_err(|e| format!("WASAPI loopback initialize_client failed: {e}"))?;
    let capture = client
        .get_audiocaptureclient()
        .map_err(|e| format!("get_audiocaptureclient failed: {e}"))?;

    Ok((
        client,
        capture,
        CaptureFormatMeta {
            sample_rate,
            channels,
            bits_per_sample,
            is_float,
            block_align,
        },
    ))
}

#[cfg(target_os = "windows")]
#[allow(clippy::too_many_arguments)]
fn capture_until_inactive_or_device_change(
    shared: &SharedHostState,
    shutdown_rx: &watch::Receiver<bool>,
    encoder: &mut NativeAudioEncoder,
    dtx: &mut DtxSilenceState,
    supervisor_start: Instant,
    seq: &mut u32,
    backoff_ms: &mut u64,
    logged_unavailable: &mut bool,
) -> Result<(), String> {
    let enumerator =
        wasapi::DeviceEnumerator::new().map_err(|e| format!("DeviceEnumerator::new failed: {e}"))?;
    let device = enumerator
        .get_default_device(wasapi::Direction::Render)
        .map_err(|e| format!("get_default_device(Render) failed: {e}"))?;
    let active_device_id = device.get_id().ok();
    let active_device_name = device
        .get_friendlyname()
        .unwrap_or_else(|_| "Default Output".into());

    let (audio_client, capture_client, meta) = open_loopback_client(&device)?;
    audio_client
        .start_stream()
        .map_err(|e| format!("WASAPI start_stream failed: {e}"))?;

    // Stream started cleanly: immediately reset retry backoff and error-log throttling so a later
    // mid-stream device unplug recovers swiftly and logs cleanly.
    *backoff_ms = 500;
    *logged_unavailable = false;

    tracing::info!(
        "Host WASAPI loopback started on '{}' ({} Hz, {} ch, {} bit {})",
        active_device_name,
        meta.sample_rate,
        meta.channels,
        meta.bits_per_sample,
        if meta.is_float { "float" } else { "pcm" }
    );
    shared.publish_audio_capture_status(true, None);
    let _ = encoder.reset();
    dtx.mark_restart();

    let mut raw_buf: Vec<u8> = Vec::with_capacity(meta.block_align.saturating_mul(2048).max(4096));
    let mut decoded_f32: Vec<f32> = Vec::new();
    let mut stereo_chunk: Vec<f32> = Vec::new();
    let mut pending_stereo: Vec<f32> = Vec::with_capacity(AUDIO_FRAME_INTERLEAVED_SAMPLES * 4);
    let mut resampler = LinearStereoResampler::new(meta.sample_rate, AUDIO_SAMPLE_RATE);

    let mut last_device_check = Instant::now();
    let mut last_packet_at = Instant::now();

    let result: Result<(), String> = (|| {
        while should_capture_audio(shared, shutdown_rx) {
            if last_device_check.elapsed() >= DEFAULT_DEVICE_CHECK_INTERVAL {
                last_device_check = Instant::now();
                if let Ok(cur_default) = enumerator.get_default_device(wasapi::Direction::Render)
                    && cur_default.get_id().ok() != active_device_id
                {
                    tracing::info!(
                        "Windows default audio output changed; switching WASAPI loopback device"
                    );
                    return Ok(());
                }
            }

            let mut drained_any = false;
            loop {
                let next_frames = capture_client
                    .get_next_packet_size()
                    .map_err(|e| format!("WASAPI get_next_packet_size failed: {e}"))?
                    .unwrap_or(0) as usize;
                if next_frames == 0 {
                    break;
                }
                drained_any = true;
                let needed_bytes = next_frames
                    .checked_mul(meta.block_align)
                    .ok_or_else(|| "WASAPI packet byte length overflow".to_string())?;
                if raw_buf.len() < needed_bytes {
                    raw_buf.resize(needed_bytes, 0);
                }

                let (frames_read, info) = capture_client
                    .read_from_device(&mut raw_buf[..needed_bytes])
                    .map_err(|e| format!("WASAPI read_from_device failed: {e}"))?;
                if frames_read == 0 {
                    break;
                }
                last_packet_at = Instant::now();

                if info.flags.data_discontinuity {
                    resampler.reset();
                }

                let valid_bytes = (frames_read as usize).saturating_mul(meta.block_align);
                if info.flags.silent {
                    // Reset resampler so stale pre-silence samples never interpolate into resumed audio.
                    resampler.reset();
                    let est_dst_frames = if meta.sample_rate == AUDIO_SAMPLE_RATE {
                        frames_read as usize
                    } else {
                        ((frames_read as u64 * AUDIO_SAMPLE_RATE as u64)
                            / meta.sample_rate.max(1) as u64) as usize
                    };
                    let zeros = est_dst_frames
                        .saturating_mul(AUDIO_CHANNELS as usize)
                        .min(MAX_PENDING_STEREO_SAMPLES);
                    pending_stereo.resize(pending_stereo.len().saturating_add(zeros), 0.0);
                } else {
                    decode_pcm_bytes_to_f32(
                        &raw_buf[..valid_bytes.min(raw_buf.len())],
                        meta.bits_per_sample,
                        meta.is_float,
                        &mut decoded_f32,
                    )?;
                    mix_to_stereo_f32(&decoded_f32, meta.channels, &mut stereo_chunk);
                    resampler.process_append(&stereo_chunk, &mut pending_stereo);
                }

                // Cap backlog so temporary thread stalls never build persistent audio latency.
                if pending_stereo.len() > MAX_PENDING_STEREO_SAMPLES {
                    let excess = pending_stereo.len() - MAX_PENDING_STEREO_SAMPLES;
                    let aligned = excess - (excess % 2);
                    pending_stereo.drain(..aligned);
                }

                // Emit exact 20 ms Opus packets
                let mut offset = 0usize;
                let elapsed_now = supervisor_start.elapsed().as_millis();
                while pending_stereo.len().saturating_sub(offset) >= AUDIO_FRAME_INTERLEAVED_SAMPLES
                {
                    let frame_slice =
                        &pending_stereo[offset..offset + AUDIO_FRAME_INTERLEAVED_SAMPLES];
                    offset += AUDIO_FRAME_INTERLEAVED_SAMPLES;

                    let decision = dtx.on_frame(is_block_silent(frame_slice), elapsed_now);
                    if !decision.should_emit {
                        continue;
                    }
                    if decision.reset_encoder {
                        let _ = encoder.reset();
                    }

                    match encoder.encode_frame(frame_slice) {
                        Ok(payload) => {
                            *seq = seq.wrapping_add(1);
                            let _ = shared.audio_tx.send(Arc::new(NativeAudioFrame {
                                seq: *seq,
                                timestamp_ms: decision.timestamp_ms,
                                sample_rate: AUDIO_SAMPLE_RATE,
                                channels: AUDIO_CHANNELS,
                                codec: AudioCodec::Opus,
                                payload,
                            }));
                        }
                        Err(err) => {
                            tracing::debug!("Skipping Opus audio frame after encode error: {err}");
                        }
                    }
                }
                if offset > 0 {
                    pending_stereo.drain(..offset);
                }
            }

            if !drained_any {
                // Loopback produces zero packets when no audio app is rendering; after 200 ms of
                // silence flush any <20 ms partial residue, reset resampler, and enter DTX silence.
                if !dtx.in_dtx_silence && last_packet_at.elapsed() >= DRY_POLL_SILENCE_DURATION {
                    dtx.enter_dry_silence();
                    pending_stereo.clear();
                    resampler.reset();
                }
                std::thread::sleep(CAPTURE_POLL_INTERVAL);
            }
        }
        Ok(())
    })();

    let _ = audio_client.stop_stream();
    tracing::info!("Host WASAPI loopback stopped");
    result
}

#[cfg(not(target_os = "windows"))]
fn run_audio_capture_supervisor(shared: Arc<SharedHostState>, shutdown_rx: watch::Receiver<bool>) {
    while !*shutdown_rx.borrow() {
        shared.publish_audio_capture_status(
            false,
            Some("Host audio capture is only supported on Windows".into()),
        );
        if !wait_until_active_or_shutdown(&shared, &shutdown_rx) {
            break;
        }
        interruptible_backoff(&shared, &shutdown_rx, Duration::from_secs(2));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dtx_silence_state_tail_suppression_dry_silence_and_monotonic_timestamps() {
        let mut dtx = DtxSilenceState::new();

        // Active burst emits monotonically spaced 20 ms timestamps even with identical wall elapsed.
        let f1 = dtx.on_frame(false, 1_000);
        let f2 = dtx.on_frame(false, 1_000);
        let f3 = dtx.on_frame(false, 1_000);
        assert!(f1.should_emit && !f1.reset_encoder);
        assert_eq!(f1.timestamp_ms, 1_000);
        assert_eq!(f2.timestamp_ms, 1_020);
        assert_eq!(f3.timestamp_ms, 1_040);

        // Exactly SILENCE_TAIL_FRAMES (10) trailing silent frames emit; 11th enters DTX suppression.
        for i in 0..SILENCE_TAIL_FRAMES {
            let d = dtx.on_frame(true, 1_060 + u128::from(i) * 20);
            assert!(d.should_emit, "tail frame {i} should emit");
        }
        let suppressed = dtx.on_frame(true, 1_300);
        assert!(!suppressed.should_emit);
        assert!(dtx.in_dtx_silence);

        // Resuming audible sound resets encoder and jumps timestamp cleanly forward to wall clock.
        let resumed = dtx.on_frame(false, 5_000);
        assert!(resumed.should_emit);
        assert!(resumed.reset_encoder);
        assert_eq!(resumed.timestamp_ms, 5_000);

        // Entering dry-poll silence saturates silent_frames_run so leading silent packets stay suppressed.
        dtx.enter_dry_silence();
        assert!(dtx.in_dtx_silence);
        assert!(!dtx.on_frame(true, 5_300).should_emit);
        assert!(!dtx.on_frame(true, 5_320).should_emit);

        // Device hot-swap restart keeps timestamps strictly monotonic even if wall_ms lagged behind.
        dtx.mark_restart();
        let post_swap = dtx.on_frame(false, 4_900);
        assert!(post_swap.should_emit);
        assert!(post_swap.reset_encoder);
        assert_eq!(post_swap.timestamp_ms, 5_020);
    }

    #[test]
    fn validate_fallback_pcm_format_accepts_supported_and_rejects_invalid() {
        assert!(validate_fallback_pcm_format(48_000, 2, 32, true, 8).is_ok());
        assert!(validate_fallback_pcm_format(44_100, 2, 16, false, 4).is_ok());
        assert!(validate_fallback_pcm_format(96_000, 6, 24, false, 18).is_ok());
        assert!(validate_fallback_pcm_format(48_000, 8, 32, false, 32).is_ok());

        // Unsupported bit depths / float combos / zero metadata / mismatched block_align rejected.
        assert!(validate_fallback_pcm_format(0, 2, 32, true, 8).is_err());
        assert!(validate_fallback_pcm_format(48_000, 0, 32, true, 8).is_err());
        assert!(validate_fallback_pcm_format(48_000, 2, 8, false, 2).is_err());
        assert!(validate_fallback_pcm_format(48_000, 2, 16, true, 4).is_err());
        assert!(validate_fallback_pcm_format(48_000, 2, 32, true, 4).is_err());
    }
}
