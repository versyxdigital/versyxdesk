use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample, StreamConfig};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use versyxdesk_core::desktop::audio::{
    AUDIO_SAMPLE_RATE, LinearStereoResampler, NativeAudioDecoder, SessionAudioPacket,
};
use versyxdesk_core::desktop::native_proto::NativeAudioFrame;

/// Bounded incoming packet queue between transport readers (Native Opus / Direct RDP PCM) and
/// the client audio decode/resample thread (64 packets accommodates bursty Windows RDPSND waves).
const AUDIO_PACKET_QUEUE_CAPACITY: usize = 64;

/// Pre-buffer target before resuming audio output after silence/underrun (40 ms = 2 Opus frames).
const JITTER_PREBUFFER_MS: usize = 40;
/// Steady-state backlog target when trimming after a network burst (120 ms).
const JITTER_TARGET_MS: usize = 120;
/// Maximum buffered audio before trimming oldest samples to preserve tight A/V sync (500 ms —
/// accommodates both 20 ms Native Opus frames and bursty Windows RDP RDPSND wave blocks).
const JITTER_MAX_MS: usize = 500;
/// Linear fade duration on underrun / start / burst-trim splice to eliminate clicks & pops (~4 ms).
const FADE_DURATION_MS: usize = 4;
/// Periodic check interval to detect when the local Windows default playback device changes.
const OUTPUT_DEVICE_CHECK_INTERVAL: Duration = Duration::from_millis(1500);

/// Perceptual volume curve (`percent^2`) so 50% sounds naturally half-loud while 0% = exact 0.0 and 100% = 1.0.
#[inline]
pub fn volume_percent_to_gain(percent: u8) -> f32 {
    let clamped = f32::from(percent.min(100)) / 100.0;
    clamped * clamped
}

/// Adaptive stereo jitter buffer with pre-buffering, burst trimming, click-free fade-out/in,
/// and per-frame smooth gain ramping.
pub struct AudioJitterRing {
    samples: VecDeque<f32>, // interleaved stereo f32 at `output_rate`
    output_rate: usize,
    prebuffer_samples: usize,
    target_samples: usize,
    max_samples: usize,
    fade_step: f32,
    priming: bool,
    last_frame: [f32; 2],
    crossfade_from: [f32; 2],
    crossfade_pos: f32,
    underrun_fade: f32,
    current_gain: f32,
    gain_ramp_step: f32,
}

impl AudioJitterRing {
    pub fn new(output_rate: u32) -> Self {
        let rate = output_rate.clamp(8_000, 384_000) as usize;
        let frames_for_ms = |ms: usize| (rate * ms / 1000).max(1);
        let prebuffer_samples = frames_for_ms(JITTER_PREBUFFER_MS) * 2;
        let target_samples = frames_for_ms(JITTER_TARGET_MS) * 2;
        let max_samples = frames_for_ms(JITTER_MAX_MS) * 2;
        let fade_frames = frames_for_ms(FADE_DURATION_MS).max(16) as f32;
        // Smooth volume changes over ~6 ms (~288 frames at 48 kHz) to prevent zipper noise.
        let ramp_frames = frames_for_ms(6).max(32) as f32;

        Self {
            samples: VecDeque::with_capacity(max_samples * 2),
            output_rate: rate,
            prebuffer_samples,
            target_samples,
            max_samples,
            fade_step: 1.0 / fade_frames,
            priming: true,
            last_frame: [0.0, 0.0],
            crossfade_from: [0.0, 0.0],
            crossfade_pos: 1.0,
            underrun_fade: 0.0,
            current_gain: 0.0,
            gain_ramp_step: 1.0 / ramp_frames,
        }
    }

    #[inline]
    pub fn buffered_ms(&self) -> u32 {
        let frames = self.samples.len() / 2;
        ((frames.saturating_mul(1000)) / self.output_rate.max(1)).min(u32::MAX as usize) as u32
    }

    pub fn clear(&mut self) {
        self.samples.clear();
        self.priming = true;
        self.underrun_fade = 0.0;
        self.last_frame = [0.0, 0.0];
        self.crossfade_from = [0.0, 0.0];
        self.crossfade_pos = 1.0;
    }

    /// Appends decoded interleaved stereo `f32` samples across a packet-drop discontinuity,
    /// smoothly fading out the tail of already-buffered audio and fading in the head of the new
    /// packet at the exact splice boundary (never interrupting clean audio at the playhead).
    pub fn push_stereo_discontinuous(&mut self, stereo_samples: &[f32]) {
        let usable = stereo_samples.len() - (stereo_samples.len() % 2);
        if usable == 0 {
            return;
        }
        let fade_frames = ((1.0 / self.fade_step).round() as usize).max(1);
        let existing_frames = self.samples.len() / 2;
        if existing_frames > 0 {
            let tail_frames = existing_frames.min(fade_frames);
            let start_frame = existing_frames - tail_frames;
            for i in 0..tail_frames {
                let scale = 1.0 - ((i + 1) as f32 / (tail_frames + 1) as f32);
                let idx = (start_frame + i) * 2;
                self.samples[idx] *= scale;
                self.samples[idx + 1] *= scale;
            }
        }
        let prev_len = self.samples.len();
        self.push_stereo(&stereo_samples[..usable]);
        let new_len = self.samples.len();
        let appended = usable.min(new_len);
        let splice_start = new_len.saturating_sub(appended);
        if splice_start > 0 || prev_len == 0 {
            let head_frames = (appended / 2).min(fade_frames);
            for i in 0..head_frames {
                let scale = (i + 1) as f32 / (head_frames + 1) as f32;
                let idx = splice_start + i * 2;
                if idx + 1 < new_len {
                    self.samples[idx] *= scale;
                    self.samples[idx + 1] *= scale;
                }
            }
        }
    }

    /// Appends decoded interleaved stereo `f32` samples at the local device sample rate.
    /// Trims oldest samples back to `target_samples` with a short click-free crossfade from
    /// `last_frame` if a network burst pushes backlog above `max_samples`.
    pub fn push_stereo(&mut self, stereo_samples: &[f32]) {
        let usable = stereo_samples.len() - (stereo_samples.len() % 2);
        if usable == 0 {
            return;
        }
        // Only grow inside pre-reserved capacity; drop oldest frames if overflowing max latency budget.
        let mut trimmed = false;
        let projected = self.samples.len().saturating_add(usable);
        if projected > self.max_samples {
            let excess = projected.saturating_sub(self.target_samples);
            let drop_count = (excess - (excess % 2)).min(self.samples.len());
            if drop_count > 0 {
                self.samples.drain(..drop_count);
                trimmed = true;
            }
        }
        if usable > self.max_samples {
            let start = (usable - self.max_samples) & !1;
            self.samples.extend(&stereo_samples[start..usable]);
            trimmed = true;
        } else {
            self.samples.extend(&stereo_samples[..usable]);
        }
        if self.samples.len() > self.max_samples {
            let excess = (self.samples.len() - self.max_samples) & !1;
            self.samples.drain(..excess);
            trimmed = true;
        }
        if trimmed && !self.priming {
            // Crossfade smoothly from `last_frame` into the new playhead over ~4 ms (no zero-step pop).
            self.crossfade_from = self.last_frame;
            self.crossfade_pos = 0.0;
        }
        if self.priming && self.samples.len() >= self.prebuffer_samples {
            self.priming = false;
        }
    }

    #[cfg(test)]
    pub fn len_samples(&self) -> usize {
        self.samples.len()
    }

    #[cfg(test)]
    pub fn is_priming(&self) -> bool {
        self.priming
    }

    /// Pulls the next stereo sample pair with smooth gain ramping & click-free underrun/trim fade.
    #[inline]
    pub fn next_stereo_frame(&mut self, target_gain: f32) -> [f32; 2] {
        // De-zipper gain ramp
        let diff = target_gain - self.current_gain;
        if diff.abs() <= self.gain_ramp_step {
            self.current_gain = target_gain;
        } else if diff > 0.0 {
            self.current_gain += self.gain_ramp_step;
        } else {
            self.current_gain -= self.gain_ramp_step;
        }

        if !self.priming && self.samples.len() >= 2 {
            let l = self.samples.pop_front().unwrap_or(0.0);
            let r = self.samples.pop_front().unwrap_or(0.0);
            let raw = [
                if l.is_finite() { l.clamp(-1.0, 1.0) } else { 0.0 },
                if r.is_finite() { r.clamp(-1.0, 1.0) } else { 0.0 },
            ];
            let blended = if self.crossfade_pos < 1.0 {
                self.crossfade_pos = (self.crossfade_pos + self.fade_step).min(1.0);
                let a = self.crossfade_pos;
                let b = 1.0 - a;
                [
                    self.crossfade_from[0] * b + raw[0] * a,
                    self.crossfade_from[1] * b + raw[1] * a,
                ]
            } else {
                raw
            };
            self.last_frame = blended;
            // Smooth fade-in from 0.0 when recovering from silence/underrun
            if self.underrun_fade < 1.0 {
                self.underrun_fade = (self.underrun_fade + self.fade_step).min(1.0);
            }
            let g = self.current_gain * self.underrun_fade;
            [blended[0] * g, blended[1] * g]
        } else {
            // Re-enter priming once completely drained; smoothly decay last sample to 0.0.
            self.priming = true;
            self.crossfade_pos = 1.0;
            if self.underrun_fade > 0.0 {
                self.underrun_fade = (self.underrun_fade - self.fade_step).max(0.0);
                let g = self.current_gain * self.underrun_fade;
                [self.last_frame[0] * g, self.last_frame[1] * g]
            } else {
                [0.0, 0.0]
            }
        }
    }
}

struct SharedAudioPlayback {
    muted: AtomicBool,
    volume_percent: AtomicU8,
    active: AtomicBool,
    shutdown: AtomicBool,
    flush_gen: AtomicU64,
    pending_barrier_gen: AtomicU64,
    output_rate: AtomicU64,
    queued_ms: Arc<AtomicU32>,
    device_broken: AtomicBool,
    wake: (Mutex<()>, Condvar),
    ring: Mutex<AudioJitterRing>,
}

impl SharedAudioPlayback {
    fn notify_wake(&self) {
        let (lock, cvar) = &self.wake;
        let _guard = lock.lock();
        cvar.notify_all();
    }

    #[inline]
    fn target_gain(&self) -> f32 {
        if !self.active.load(Ordering::Relaxed) || self.muted.load(Ordering::Relaxed) {
            0.0
        } else {
            volume_percent_to_gain(self.volume_percent.load(Ordering::Relaxed))
        }
    }
}

/// Client-side low-latency Opus decoder + `cpal` audio playback engine.
///
/// Invariants:
/// - Holds ZERO open OS audio output handles while inactive (Mission Control or muted).
/// - Never blocks the GPUI UI thread or the Tokio network reader.
/// - Automatically recovers when the user switches or unplugs local speakers/headphones.
pub struct ClientAudioPlayer {
    packet_tx: mpsc::Sender<SessionAudioPacket>,
    shared: Arc<SharedAudioPlayback>,
}

impl ClientAudioPlayer {
    pub fn new(initial_muted: bool, initial_volume_percent: u8) -> Self {
        let (packet_tx, packet_rx) = mpsc::channel::<SessionAudioPacket>(AUDIO_PACKET_QUEUE_CAPACITY);
        let shared = Arc::new(SharedAudioPlayback {
            muted: AtomicBool::new(initial_muted),
            volume_percent: AtomicU8::new(initial_volume_percent.min(100)),
            active: AtomicBool::new(false),
            shutdown: AtomicBool::new(false),
            flush_gen: AtomicU64::new(1),
            pending_barrier_gen: AtomicU64::new(1),
            output_rate: AtomicU64::new(u64::from(AUDIO_SAMPLE_RATE)),
            queued_ms: Arc::new(AtomicU32::new(0)),
            device_broken: AtomicBool::new(false),
            wake: (Mutex::new(()), Condvar::new()),
            ring: Mutex::new(AudioJitterRing::new(AUDIO_SAMPLE_RATE)),
        });

        // Background Opus decode + resample thread (reads blocking_recv from bounded packet channel)
        {
            let dec_shared = shared.clone();
            let _ = std::thread::Builder::new()
                .name("versyxdesk-audio-decode".into())
                .spawn(move || {
                    run_audio_decode_loop(dec_shared, packet_rx);
                });
        }

        // Background cpal device supervisor thread (opens output stream only while active && !muted)
        {
            let out_shared = shared.clone();
            let _ = std::thread::Builder::new()
                .name("versyxdesk-audio-out".into())
                .spawn(move || {
                    run_audio_output_supervisor(out_shared);
                });
        }

        Self { packet_tx, shared }
    }

    pub fn sender(&self) -> mpsc::Sender<SessionAudioPacket> {
        self.packet_tx.clone()
    }

    pub fn queued_ms_handle(&self) -> Arc<AtomicU32> {
        self.shared.queued_ms.clone()
    }

    pub fn set_muted(&self, muted: bool) {
        let prev = self.shared.muted.swap(muted, Ordering::SeqCst);
        if prev == muted {
            return;
        }
        if !muted && self.shared.active.load(Ordering::Acquire) {
            // Clear stale buffered samples cleanly when already active; if `set_active(true)` is
            // called right after, it clears once instead of double-clearing.
            self.clear_buffer();
        }
        // When muting, let `fill_output_buffer` ramp `current_gain` down smoothly to 0.0 before
        // `run_audio_output_supervisor` drops the `cpal::Stream` (click-free mute).
        self.shared.notify_wake();
    }

    pub fn set_volume_percent(&self, percent: u8) {
        self.shared
            .volume_percent
            .store(percent.min(100), Ordering::SeqCst);
    }

    pub fn set_active(&self, active: bool) {
        let prev = self.shared.active.swap(active, Ordering::SeqCst);
        if prev == active {
            return;
        }
        if active {
            self.clear_buffer();
        }
        self.shared.notify_wake();
    }

    /// Resets jitter buffer & decoder state for a freshly attached or reconnected session.
    pub fn reset_for_session(&self, active: bool) {
        self.shared.active.store(active, Ordering::SeqCst);
        self.clear_buffer();
        self.shared.notify_wake();
    }

    pub fn clear_buffer(&self) {
        let next_gen = self.shared.flush_gen.fetch_add(1, Ordering::SeqCst) + 1;
        if let Ok(mut ring) = self.shared.ring.lock() {
            ring.clear();
        }
        self.shared.queued_ms.store(0, Ordering::Relaxed);
        // Queue a barrier marker so the decode thread discards any pre-switch packets already
        // sitting in `packet_rx` before accepting packets from the newly attached session.
        if self
            .packet_tx
            .try_send(SessionAudioPacket::FlushBarrier(next_gen))
            .is_ok()
        {
            self.shared
                .pending_barrier_gen
                .fetch_max(next_gen, Ordering::SeqCst);
        }
    }
}

impl Drop for ClientAudioPlayer {
    fn drop(&mut self) {
        self.shared.active.store(false, Ordering::SeqCst);
        self.shared.shutdown.store(true, Ordering::SeqCst);
        self.shared.notify_wake();
    }
}

fn should_run_output(shared: &SharedAudioPlayback) -> bool {
    !shared.shutdown.load(Ordering::Acquire)
        && shared.active.load(Ordering::Acquire)
        && !shared.muted.load(Ordering::Acquire)
}

struct AudioPacketDecoderState {
    decoder: NativeAudioDecoder,
    resampler: LinearStereoResampler,
    cur_out_rate: u32,
    decoded_pcm: Vec<f32>,
    resampled_pcm: Vec<f32>,
    last_seq: Option<u32>,
    last_was_pcm: bool,
    seen_flush_gen: u64,
}

impl AudioPacketDecoderState {
    fn new(initial_out_rate: u32, initial_flush_gen: u64) -> Result<Self, String> {
        Ok(Self {
            decoder: NativeAudioDecoder::new()?,
            resampler: LinearStereoResampler::new(AUDIO_SAMPLE_RATE, initial_out_rate),
            cur_out_rate: initial_out_rate,
            decoded_pcm: Vec::with_capacity(2048),
            resampled_pcm: Vec::with_capacity(2560),
            last_seq: None,
            last_was_pcm: false,
            seen_flush_gen: initial_flush_gen,
        })
    }

    fn reset_sequence(&mut self) {
        self.last_seq = None;
    }

    fn ingest_packet(
        &mut self,
        packet: &SessionAudioPacket,
        flush_gen: u64,
        target_rate: u32,
        ring: &Mutex<AudioJitterRing>,
        queued_ms: &AtomicU32,
    ) {
        match packet {
            SessionAudioPacket::FlushBarrier(barrier_gen) => {
                if *barrier_gen > self.seen_flush_gen {
                    self.seen_flush_gen = *barrier_gen;
                }
                if !self.last_was_pcm {
                    let _ = self.decoder.reset();
                }
                self.resampler.reset();
                self.last_seq = None;
                // Clear ring inside the decode thread at the exact barrier boundary so any packet
                // decoded concurrently with `clear_buffer()` cannot leak ahead of the new session.
                if let Ok(mut guard) = ring.lock() {
                    guard.clear();
                }
                queued_ms.store(0, Ordering::Relaxed);
            }
            SessionAudioPacket::Opus(frame) => {
                let needs_reset = self.last_was_pcm || flush_gen != self.seen_flush_gen;
                if needs_reset {
                    self.seen_flush_gen = flush_gen;
                    let _ = self.decoder.reset();
                    self.resampler.reset();
                    self.last_seq = None;
                    self.last_was_pcm = false;
                }
                self.ingest_frame(frame, flush_gen, target_rate, ring, Some(queued_ms));
            }
            SessionAudioPacket::PcmStereo48k { seq, samples } => {
                if flush_gen != self.seen_flush_gen || !self.last_was_pcm {
                    self.seen_flush_gen = flush_gen;
                    self.resampler.reset();
                    self.last_seq = None;
                    self.last_was_pcm = true;
                }
                if target_rate != self.cur_out_rate {
                    self.cur_out_rate = target_rate;
                    self.resampler = LinearStereoResampler::new(AUDIO_SAMPLE_RATE, self.cur_out_rate);
                }
                let discontinuity = self
                    .last_seq
                    .is_some_and(|prev| seq.wrapping_sub(prev) != 1);
                if discontinuity {
                    self.resampler.reset();
                }
                self.last_seq = Some(*seq);
                if samples.len() < 2 {
                    return;
                }
                if self.cur_out_rate == AUDIO_SAMPLE_RATE {
                    if let Ok(mut guard) = ring.lock() {
                        if discontinuity {
                            guard.push_stereo_discontinuous(samples);
                        } else {
                            guard.push_stereo(samples);
                        }
                        queued_ms.store(guard.buffered_ms(), Ordering::Relaxed);
                    }
                } else {
                    self.resampled_pcm.clear();
                    self.resampler
                        .process_append(samples, &mut self.resampled_pcm);
                    if !self.resampled_pcm.is_empty()
                        && let Ok(mut guard) = ring.lock()
                    {
                        if discontinuity {
                            guard.push_stereo_discontinuous(&self.resampled_pcm);
                        } else {
                            guard.push_stereo(&self.resampled_pcm);
                        }
                        queued_ms.store(guard.buffered_ms(), Ordering::Relaxed);
                    }
                }
            }
        }
    }

    /// Decodes one incoming Opus frame (handling flush epochs, rate changes, and 1–2 packet PLC gaps)
    /// and pushes resampled stereo PCM into `ring`.
    fn ingest_frame(
        &mut self,
        frame: &NativeAudioFrame,
        flush_gen: u64,
        target_rate: u32,
        ring: &Mutex<AudioJitterRing>,
        queued_ms: Option<&AtomicU32>,
    ) {
        if flush_gen != self.seen_flush_gen {
            self.seen_flush_gen = flush_gen;
            let _ = self.decoder.reset();
            self.resampler.reset();
            self.last_seq = None;
        }

        if target_rate != self.cur_out_rate {
            self.cur_out_rate = target_rate;
            self.resampler = LinearStereoResampler::new(AUDIO_SAMPLE_RATE, self.cur_out_rate);
        }

        // Handle sequence gaps explicitly:
        // - delta == 1: consecutive frame
        // - delta == 2 | 3: conceal 1 or 2 missing 20 ms frames via Opus PLC
        // - delta == 0 | delta > 3: DTX silence resume or discontinuity -> clean decoder/resampler reset
        if let Some(prev) = self.last_seq {
            let delta = frame.seq.wrapping_sub(prev);
            if delta == 2 || delta == 3 {
                let plc_count = delta - 1;
                for _ in 0..plc_count {
                    if self.decoder.decode_plc(&mut self.decoded_pcm).is_ok()
                        && !self.decoded_pcm.is_empty()
                    {
                        self.resampled_pcm.clear();
                        self.resampler
                            .process_append(&self.decoded_pcm, &mut self.resampled_pcm);
                        if let Ok(mut guard) = ring.lock() {
                            guard.push_stereo(&self.resampled_pcm);
                        }
                    }
                }
            } else if delta == 0 || delta > 3 {
                let _ = self.decoder.reset();
                self.resampler.reset();
            }
        }
        self.last_seq = Some(frame.seq);

        if let Err(err) = self
            .decoder
            .decode_frame(&frame.payload, &mut self.decoded_pcm)
        {
            tracing::debug!("Dropping corrupt Opus audio frame seq={}: {err}", frame.seq);
            return;
        }
        if self.decoded_pcm.is_empty() {
            return;
        }

        self.resampled_pcm.clear();
        self.resampler
            .process_append(&self.decoded_pcm, &mut self.resampled_pcm);
        if !self.resampled_pcm.is_empty()
            && let Ok(mut guard) = ring.lock()
        {
            guard.push_stereo(&self.resampled_pcm);
            if let Some(q) = queued_ms {
                q.store(guard.buffered_ms(), Ordering::Relaxed);
            }
        }
    }
}

fn process_audio_queue_packet(
    packet: SessionAudioPacket,
    state: &mut AudioPacketDecoderState,
    shared: &SharedAudioPlayback,
    packet_rx: &mut mpsc::Receiver<SessionAudioPacket>,
) {
    if let SessionAudioPacket::FlushBarrier(barrier_gen) = packet {
        state.ingest_packet(
            &SessionAudioPacket::FlushBarrier(barrier_gen),
            barrier_gen,
            shared.output_rate.load(Ordering::Acquire) as u32,
            &shared.ring,
            &shared.queued_ms,
        );
        return;
    }
    let flush_gen = shared.flush_gen.load(Ordering::Acquire);
    let barrier_gen = shared.pending_barrier_gen.load(Ordering::Acquire);
    if state.seen_flush_gen < flush_gen && barrier_gen < flush_gen {
        // The latest `FlushBarrier(flush_gen)` could not fit because `packet_rx` was full of old
        // packets: drain the queued backlog cleanly (ignoring older barriers), reset codec/ring,
        // and advance `seen_flush_gen = flush_gen` immediately so playback never stalls!
        while let Ok(queued) = packet_rx.try_recv() {
            if let SessionAudioPacket::FlushBarrier(g) = queued
                && g >= flush_gen
            {
                break;
            }
        }
        state.seen_flush_gen = flush_gen;
        if !state.last_was_pcm {
            let _ = state.decoder.reset();
        }
        state.reset_sequence();
        state.resampler.reset();
        if let Ok(mut guard) = shared.ring.lock() {
            guard.clear();
        }
        shared.queued_ms.store(0, Ordering::Relaxed);
        return;
    }
    if state.seen_flush_gen < barrier_gen {
        // Discard stale packets queued before the most recent session-switch / clear barrier.
        return;
    }
    if !should_run_output(shared) {
        state.reset_sequence();
        return;
    }

    let target_rate = shared.output_rate.load(Ordering::Acquire) as u32;
    state.ingest_packet(&packet, flush_gen, target_rate, &shared.ring, &shared.queued_ms);
}

fn run_audio_decode_loop(
    shared: Arc<SharedAudioPlayback>,
    mut packet_rx: mpsc::Receiver<SessionAudioPacket>,
) {
    let mut state = match AudioPacketDecoderState::new(
        shared.output_rate.load(Ordering::Acquire) as u32,
        shared.flush_gen.load(Ordering::Acquire),
    ) {
        Ok(s) => s,
        Err(err) => {
            tracing::error!("Failed initializing client Opus audio decoder: {err}");
            return;
        }
    };

    while let Some(packet) = packet_rx.blocking_recv() {
        if shared.shutdown.load(Ordering::Acquire) {
            break;
        }
        process_audio_queue_packet(packet, &mut state, &shared, &mut packet_rx);
    }
}

fn fill_output_buffer<T: SizedSample + FromSample<f32>>(
    out: &mut [T],
    channels: usize,
    shared: &SharedAudioPlayback,
) {
    let target_gain = shared.target_gain();
    // Briefly retry `try_lock` (microsecond decode-thread hold) to avoid hard-zero audio clicks.
    let mut ring_opt = None;
    for _ in 0..12 {
        if let Ok(guard) = shared.ring.try_lock() {
            ring_opt = Some(guard);
            break;
        }
        std::hint::spin_loop();
    }
    let Some(mut ring) = ring_opt else {
        for s in out.iter_mut() {
            *s = T::EQUILIBRIUM;
        }
        return;
    };

    if channels == 0 {
        return;
    }
    match channels {
        2 => {
            for frame in out.as_chunks_mut::<2>().0 {
                let [l, r] = ring.next_stereo_frame(target_gain);
                frame[0] = T::from_sample(l);
                frame[1] = T::from_sample(r);
            }
        }
        1 => {
            for sample in out.iter_mut() {
                let [l, r] = ring.next_stereo_frame(target_gain);
                *sample = T::from_sample(((l + r) * 0.5).clamp(-1.0, 1.0));
            }
        }
        n => {
            for frame in out.chunks_exact_mut(n) {
                let [l, r] = ring.next_stereo_frame(target_gain);
                frame[0] = T::from_sample(l);
                frame[1] = T::from_sample(r);
                for ch in &mut frame[2..] {
                    *ch = T::EQUILIBRIUM;
                }
            }
        }
    }
    shared
        .queued_ms
        .store(ring.buffered_ms(), Ordering::Relaxed);
}

fn open_default_cpal_output(
    shared: &Arc<SharedAudioPlayback>,
) -> Result<(cpal::Stream, Option<cpal::DeviceId>, u32), String> {
    let host = cpal::default_host();
    let device = host
        .default_output_device()
        .ok_or_else(|| "No local default audio output device available".to_string())?;
    let device_id = device.id().ok();
    let default_cfg = device
        .default_output_config()
        .map_err(|e| format!("Failed reading default audio output config: {e}"))?;

    let sample_format = default_cfg.sample_format();
    let out_rate = default_cfg.sample_rate();
    let channels = default_cfg.channels() as usize;
    let stream_cfg: StreamConfig = default_cfg.into();

    // Update jitter ring & resampler to match the actual local device sample rate, and always clear
    // stale samples on (re-)open so same-rate output device switches start with a click-free fade-in.
    let prev_rate = shared
        .output_rate
        .swap(u64::from(out_rate), Ordering::SeqCst) as u32;
    if let Ok(mut ring) = shared.ring.lock() {
        if prev_rate != out_rate {
            *ring = AudioJitterRing::new(out_rate);
        } else {
            ring.clear();
        }
    }
    shared.queued_ms.store(0, Ordering::Relaxed);

    shared.device_broken.store(false, Ordering::SeqCst);
    let err_shared = shared.clone();
    let err_fn = move |err| {
        tracing::warn!("Local audio output stream error: {err}");
        err_shared.device_broken.store(true, Ordering::SeqCst);
        err_shared.notify_wake();
    };

    let cb_shared = shared.clone();
    let stream = match sample_format {
        SampleFormat::F32 => device
            .build_output_stream(
                stream_cfg,
                move |data: &mut [f32], _| fill_output_buffer(data, channels, &cb_shared),
                err_fn,
                None,
            )
            .map_err(|e| format!("Failed building F32 audio output stream: {e}"))?,
        SampleFormat::I16 => device
            .build_output_stream(
                stream_cfg,
                move |data: &mut [i16], _| fill_output_buffer(data, channels, &cb_shared),
                err_fn,
                None,
            )
            .map_err(|e| format!("Failed building I16 audio output stream: {e}"))?,
        SampleFormat::U16 => device
            .build_output_stream(
                stream_cfg,
                move |data: &mut [u16], _| fill_output_buffer(data, channels, &cb_shared),
                err_fn,
                None,
            )
            .map_err(|e| format!("Failed building U16 audio output stream: {e}"))?,
        SampleFormat::I24 => device
            .build_output_stream(
                stream_cfg,
                move |data: &mut [cpal::I24], _| fill_output_buffer(data, channels, &cb_shared),
                err_fn,
                None,
            )
            .map_err(|e| format!("Failed building I24 audio output stream: {e}"))?,
        SampleFormat::I32 => device
            .build_output_stream(
                stream_cfg,
                move |data: &mut [i32], _| fill_output_buffer(data, channels, &cb_shared),
                err_fn,
                None,
            )
            .map_err(|e| format!("Failed building I32 audio output stream: {e}"))?,
        SampleFormat::F64 => device
            .build_output_stream(
                stream_cfg,
                move |data: &mut [f64], _| fill_output_buffer(data, channels, &cb_shared),
                err_fn,
                None,
            )
            .map_err(|e| format!("Failed building F64 audio output stream: {e}"))?,
        SampleFormat::U8 => device
            .build_output_stream(
                stream_cfg,
                move |data: &mut [u8], _| fill_output_buffer(data, channels, &cb_shared),
                err_fn,
                None,
            )
            .map_err(|e| format!("Failed building U8 audio output stream: {e}"))?,
        other => {
            // Fall back to F32 (supported via WASAPI AUTOCONVERTPCM on Windows endpoints).
            tracing::debug!(
                "Default output sample format {other:?}; falling back to F32 output stream"
            );
            device
                .build_output_stream(
                    stream_cfg,
                    move |data: &mut [f32], _| fill_output_buffer(data, channels, &cb_shared),
                    err_fn,
                    None,
                )
                .map_err(|e| format!("Failed building fallback F32 audio output stream: {e}"))?
        }
    };

    stream
        .play()
        .map_err(|e| format!("Failed starting local audio output stream: {e}"))?;
    Ok((stream, device_id, out_rate))
}

fn run_audio_output_supervisor(shared: Arc<SharedAudioPlayback>) {
    let mut backoff_ms: u64 = 500;
    let mut logged_error = false;

    while !shared.shutdown.load(Ordering::Acquire) {
        if !should_run_output(&shared) {
            backoff_ms = 500;
            logged_error = false;
            let (lock, cvar) = &shared.wake;
            let Ok(mut guard) = lock.lock() else { break };
            while !shared.shutdown.load(Ordering::Acquire) && !should_run_output(&shared) {
                match cvar.wait(guard) {
                    Ok(next) => guard = next,
                    Err(_) => return,
                }
            }
            continue;
        }

        match open_default_cpal_output(&shared) {
            Ok((stream, active_device_id, out_rate)) => {
                backoff_ms = 500;
                logged_error = false;
                tracing::info!("Client audio output opened ({out_rate} Hz)");

                let mut last_device_check = Instant::now();
                let (lock, cvar) = &shared.wake;
                let Ok(initial_guard) = lock.lock() else {
                    drop(stream);
                    break;
                };
                let mut guard = Some(initial_guard);

                while should_run_output(&shared) && !shared.device_broken.load(Ordering::Acquire) {
                    let wait_for = OUTPUT_DEVICE_CHECK_INTERVAL
                        .saturating_sub(last_device_check.elapsed())
                        .max(Duration::from_millis(50));
                    let Some(cur_guard) = guard.take() else {
                        break;
                    };
                    match cvar.wait_timeout(cur_guard, wait_for) {
                        Ok((next, _)) => guard = Some(next),
                        Err(_) => {
                            drop(stream);
                            return;
                        }
                    }

                    if !should_run_output(&shared) || shared.device_broken.load(Ordering::Acquire) {
                        break;
                    }
                    if last_device_check.elapsed() >= OUTPUT_DEVICE_CHECK_INTERVAL {
                        last_device_check = Instant::now();
                        drop(guard.take());
                        let changed = cpal::default_host()
                            .default_output_device()
                            .and_then(|d| d.id().ok())
                            != active_device_id;
                        if changed {
                            tracing::info!(
                                "Local default audio output changed; re-opening playback stream"
                            );
                            break;
                        }
                        match lock.lock() {
                            Ok(next) => guard = Some(next),
                            Err(_) => {
                                drop(stream);
                                return;
                            }
                        }
                    }
                }
                // Release the wake lock and let `fill_output_buffer` ramp gain smoothly to 0.0
                // (~12 ms) before closing the `cpal::Stream` on normal mute/deactivate (skip on
                // default-device hot-swap, shutdown, or broken device where gain isn't ramping to 0).
                drop(guard);
                if !should_run_output(&shared)
                    && !shared.shutdown.load(Ordering::Acquire)
                    && !shared.device_broken.load(Ordering::Acquire)
                {
                    std::thread::sleep(Duration::from_millis(12));
                }
                drop(stream);
                if let Ok(mut ring) = shared.ring.lock() {
                    ring.clear();
                }
                shared.queued_ms.store(0, Ordering::Relaxed);
                tracing::debug!("Client audio output stream closed");
            }
            Err(err) => {
                if !logged_error {
                    tracing::warn!("Client audio output unavailable: {err}");
                    logged_error = true;
                } else {
                    tracing::debug!("Client audio output retry failed: {err}");
                }
                let (lock, cvar) = &shared.wake;
                if let Ok(guard) = lock.lock() {
                    let _ = cvar.wait_timeout_while(
                        guard,
                        Duration::from_millis(backoff_ms),
                        |_| should_run_output(&shared),
                    );
                } else {
                    std::thread::sleep(Duration::from_millis(backoff_ms));
                }
                backoff_ms = (backoff_ms * 2).min(2_000);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volume_percent_to_gain_uses_smooth_clamped_perceptual_curve() {
        assert_eq!(volume_percent_to_gain(0), 0.0);
        assert!((volume_percent_to_gain(50) - 0.25).abs() < 1e-6);
        assert_eq!(volume_percent_to_gain(100), 1.0);
        assert_eq!(volume_percent_to_gain(255), 1.0);
    }

    #[test]
    fn audio_jitter_ring_prebuffers_trims_bursts_and_fades_on_underrun() {
        let mut ring = AudioJitterRing::new(48_000);
        assert!(ring.is_priming());

        // Pushing 20 ms (< 40 ms prebuffer) stays in priming and outputs silence.
        ring.push_stereo(&vec![0.5f32; 960 * 2]);
        assert!(ring.is_priming());
        assert_eq!(ring.next_stereo_frame(1.0), [0.0, 0.0]);

        // Pushing a second 20 ms reaches 40 ms prebuffer and starts smooth fade-in playback.
        ring.push_stereo(&vec![0.5f32; 960 * 2]);
        assert!(!ring.is_priming());
        let mut last_sample = 0.0f32;
        for _ in 0..400 {
            let [l, r] = ring.next_stereo_frame(1.0);
            assert!((l - r).abs() < 1e-6);
            last_sample = l;
        }
        assert!(last_sample > 0.45, "expected ramped playback near 0.5, got {last_sample}");

        // Pushing a huge 667 ms burst (> 500 ms JITTER_MAX_MS) trims backlog back to
        // <= max_samples (500 ms) AND crossfades smoothly from `last_frame` (+0.5 -> -0.5, no zero-step click).
        ring.push_stereo(&vec![-0.5f32; 32_000 * 2]);
        assert!(
            ring.len_samples() <= (48_000 * JITTER_MAX_MS / 1000) * 2,
            "ring exceeded max latency cap: {} samples",
            ring.len_samples()
        );
        assert!(
            ring.len_samples() < (32_000 * 2),
            "667 ms burst must actually trigger burst trimming (got {} samples)",
            ring.len_samples()
        );
        let [after_trim_l, _] = ring.next_stereo_frame(1.0);
        assert!(
            (after_trim_l - last_sample).abs() < 0.05,
            "first sample after mid-playback burst trim must crossfade smoothly from previous amplitude {last_sample} (got {after_trim_l})"
        );

        // Draining completely enters smooth underrun fade to 0.0 instead of hard-stepping to zero.
        let remaining_frames = ring.len_samples() / 2;
        for _ in 0..remaining_frames {
            let _ = ring.next_stereo_frame(1.0);
        }
        let fade_start = ring.next_stereo_frame(1.0)[0];
        assert!(
            fade_start.abs() > 0.4,
            "underrun should fade smoothly, not hard-zero (got {fade_start})"
        );
        let mut fade_end = fade_start;
        for _ in 0..300 {
            fade_end = ring.next_stereo_frame(1.0)[0];
        }
        assert_eq!(fade_end, 0.0);
        assert!(ring.is_priming());
    }

    #[test]
    fn fill_output_buffer_handles_mono_stereo_and_surround_channels() {
        let shared = SharedAudioPlayback {
            muted: AtomicBool::new(false),
            volume_percent: AtomicU8::new(100),
            active: AtomicBool::new(true),
            shutdown: AtomicBool::new(false),
            flush_gen: AtomicU64::new(1),
            pending_barrier_gen: AtomicU64::new(1),
            output_rate: AtomicU64::new(48_000),
            queued_ms: Arc::new(AtomicU32::new(0)),
            device_broken: AtomicBool::new(false),
            wake: (Mutex::new(()), Condvar::new()),
            ring: Mutex::new(AudioJitterRing::new(48_000)),
        };

        // Prime ring with 60 ms of constant stereo signal (L=0.8, R=0.2)
        {
            let mut ring = shared.ring.lock().unwrap();
            let mut stereo = Vec::with_capacity(2880 * 2);
            for _ in 0..2880 {
                stereo.push(0.8);
                stereo.push(0.2);
            }
            ring.push_stereo(&stereo);
            // Warm up ramp
            for _ in 0..400 {
                let _ = ring.next_stereo_frame(1.0);
            }
        }

        // Surround 6-ch output places L/R in channels 0..2 and silences 2..6
        let mut surround = vec![99.0f32; 6 * 10];
        fill_output_buffer(&mut surround, 6, &shared);
        for frame in surround.as_chunks::<6>().0 {
            assert!(frame[0] > 0.7 && frame[1] > 0.15);
            assert_eq!(&frame[2..6], &[0.0, 0.0, 0.0, 0.0]);
        }

        // Mono averages L and R cleanly
        let mut mono = vec![0.0f32; 10];
        fill_output_buffer(&mut mono, 1, &shared);
        assert!(mono.iter().all(|&v| (v - 0.5).abs() < 0.05));

        // Integer sample formats (i16, u16, i32) convert cleanly without clipping/panic
        let mut stereo_i16 = vec![0i16; 20];
        fill_output_buffer(&mut stereo_i16, 2, &shared);
        assert!(stereo_i16.iter().any(|&v| v > 5_000));

        let mut stereo_u16 = vec![0u16; 20];
        fill_output_buffer(&mut stereo_u16, 2, &shared);
        assert!(stereo_u16.iter().any(|&v| v > 36_000));

        let mut stereo_i32 = vec![0i32; 20];
        fill_output_buffer(&mut stereo_i32, 2, &shared);
        assert!(stereo_i32.iter().any(|&v| v > 100_000_000));

        // Muting ramps output smoothly down to zero (0.0)
        shared.muted.store(true, Ordering::SeqCst);
        let mut fade_out = vec![0.0f32; 800 * 2];
        fill_output_buffer(&mut fade_out, 2, &shared);
        assert!(fade_out[0] > 0.0);
        assert_eq!(*fade_out.last().unwrap(), 0.0);

        // Inactive player also outputs exact silence
        shared.muted.store(false, Ordering::SeqCst);
        shared.active.store(false, Ordering::SeqCst);
        let mut inactive = vec![0.0f32; 10 * 2];
        fill_output_buffer(&mut inactive, 2, &shared);
        assert!(inactive.iter().all(|&v| v == 0.0));
    }

    #[test]
    fn audio_jitter_ring_clear_nan_odd_slice_and_decoder_seq_gaps() {
        use versyxdesk_core::desktop::audio::{
            AUDIO_CHANNELS, AUDIO_FRAME_INTERLEAVED_SAMPLES, NativeAudioEncoder,
        };
        use versyxdesk_core::desktop::native_proto::AudioCodec;

        let mut ring = AudioJitterRing::new(48_000);
        // Odd-length slice & NaN samples are handled cleanly
        ring.push_stereo(&[f32::NAN, 2.0, -2.0]);
        assert_eq!(ring.len_samples(), 2);
        ring.clear();
        assert_eq!(ring.len_samples(), 0);
        assert!(ring.is_priming());

        // Test AudioPacketDecoderState across delta == 1, delta == 2 (1 PLC), delta == 3 (2 PLC),
        // delta > 3 (reset), delta == 0 (reset), and flush_gen epoch reset.
        let mut enc = NativeAudioEncoder::new().expect("encoder");
        let make_pkt = |enc: &mut NativeAudioEncoder, seq: u32| NativeAudioFrame {
            seq,
            timestamp_ms: seq * 20,
            sample_rate: AUDIO_SAMPLE_RATE,
            channels: AUDIO_CHANNELS,
            codec: AudioCodec::Opus,
            payload: enc
                .encode_frame(&vec![0.2f32; AUDIO_FRAME_INTERLEAVED_SAMPLES])
                .expect("encode"),
        };

        let shared_ring = Mutex::new(AudioJitterRing::new(AUDIO_SAMPLE_RATE));
        let mut dec_state = AudioPacketDecoderState::new(AUDIO_SAMPLE_RATE, 1).expect("dec state");

        // seq 1 -> 1 frame (1920 samples)
        dec_state.ingest_frame(&make_pkt(&mut enc, 1), 1, AUDIO_SAMPLE_RATE, &shared_ring, None);
        assert_eq!(shared_ring.lock().unwrap().len_samples(), 1920);

        // seq 2 (delta == 1) -> +1 frame (3840 samples)
        dec_state.ingest_frame(&make_pkt(&mut enc, 2), 1, AUDIO_SAMPLE_RATE, &shared_ring, None);
        assert_eq!(shared_ring.lock().unwrap().len_samples(), 3840);

        // seq 4 (delta == 2) -> 1 PLC frame + 1 decoded frame (+3840 samples = 7680)
        dec_state.ingest_frame(&make_pkt(&mut enc, 4), 1, AUDIO_SAMPLE_RATE, &shared_ring, None);
        assert_eq!(shared_ring.lock().unwrap().len_samples(), 7680);

        // Clear ring, test seq 7 (delta == 3) -> 2 PLC frames + 1 decoded frame (5760 samples)
        shared_ring.lock().unwrap().clear();
        dec_state.ingest_frame(&make_pkt(&mut enc, 7), 1, AUDIO_SAMPLE_RATE, &shared_ring, None);
        assert_eq!(shared_ring.lock().unwrap().len_samples(), 5760);

        // Clear ring, test seq 20 (delta > 3 -> reset, no PLC) -> 1 decoded frame (1920 samples)
        shared_ring.lock().unwrap().clear();
        dec_state.ingest_frame(&make_pkt(&mut enc, 20), 1, AUDIO_SAMPLE_RATE, &shared_ring, None);
        assert_eq!(shared_ring.lock().unwrap().len_samples(), 1920);

        // Clear ring, test flush_gen bump (2) -> resets sequence cleanly without PLC
        shared_ring.lock().unwrap().clear();
        dec_state.ingest_frame(&make_pkt(&mut enc, 22), 2, AUDIO_SAMPLE_RATE, &shared_ring, None);
        assert_eq!(shared_ring.lock().unwrap().len_samples(), 1920);

        // Test Direct RDP 48 kHz PCM packet ingestion + 44.1 kHz resampling + seamless Opus switch
        let queued_ms = AtomicU32::new(0);
        shared_ring.lock().unwrap().clear();
        let pcm_pkt = SessionAudioPacket::PcmStereo48k {
            seq: 1,
            samples: Arc::from(vec![0.35f32; 960 * 2]),
        };
        dec_state.ingest_packet(&pcm_pkt, 2, AUDIO_SAMPLE_RATE, &shared_ring, &queued_ms);
        assert_eq!(shared_ring.lock().unwrap().len_samples(), 1920);
        assert_eq!(queued_ms.load(Ordering::Relaxed), 20);

        // Sequence gap on PcmStereo48k (seq 1 -> seq 4) keeps already-buffered playhead audio
        // uninterrupted while smoothly fading out the old tail & fading in the new head at the
        // exact splice boundary!
        {
            let mut ring = shared_ring.lock().unwrap();
            ring.clear();
            // Prime with 2 packets of +0.6 (40 ms -> priming becomes false) and advance past fade-in
            ring.push_stereo(&vec![0.6f32; 1920 * 2]);
            for _ in 0..400 {
                let _ = ring.next_stereo_frame(1.0);
            }
            let [before_gap, _] = ring.next_stereo_frame(1.0);
            assert!(before_gap > 0.55, "steady playhead should be ~0.6, got {before_gap}");
        }
        let gapped_pcm = SessionAudioPacket::PcmStereo48k {
            seq: 4,
            samples: Arc::from(vec![0.8f32; 960 * 2]),
        };
        dec_state.ingest_packet(&gapped_pcm, 2, AUDIO_SAMPLE_RATE, &shared_ring, &queued_ms);
        {
            let mut ring = shared_ring.lock().unwrap();
            // Current playhead (well before the splice) MUST remain uninterrupted (~0.6, not 0!)
            let [still_clean, _] = ring.next_stereo_frame(1.0);
            assert!(
                still_clean > 0.55,
                "existing buffered audio ahead of PCM seq gap must not dip to 0 (got {still_clean})"
            );
            // Advance to the exact splice boundary (1920 - 402 = 1518 frames remaining from old buffer)
            let mut last_old = still_clean;
            for _ in 0..1518 {
                last_old = ring.next_stereo_frame(1.0)[0];
            }
            let [first_new, _] = ring.next_stereo_frame(1.0);
            assert!(
                last_old.abs() < 0.05 && first_new.abs() < 0.05,
                "tail of old buffer ({last_old}) and head of gapped packet ({first_new}) must both taper near 0 at splice"
            );
        }

        // Resample 48 kHz PCM -> 44.1 kHz output cleanly
        shared_ring.lock().unwrap().clear();
        dec_state.ingest_packet(&pcm_pkt, 2, 44_100, &shared_ring, &queued_ms);
        let resampled_len = shared_ring.lock().unwrap().len_samples();
        assert!(
            (1700..=1820).contains(&resampled_len),
            "expected ~1764 resampled samples at 44.1 kHz, got {resampled_len}"
        );

        // Switching back to Opus resets sequence cleanly without spurious PLC
        shared_ring.lock().unwrap().clear();
        let opus_pkt = SessionAudioPacket::Opus(make_pkt(&mut enc, 50));
        dec_state.ingest_packet(&opus_pkt, 2, AUDIO_SAMPLE_RATE, &shared_ring, &queued_ms);
        assert_eq!(shared_ring.lock().unwrap().len_samples(), 1920);

        // FlushBarrier & full-queue fallback drain (via real `process_audio_queue_packet`)
        let shared = Arc::new(SharedAudioPlayback {
            muted: AtomicBool::new(false),
            volume_percent: AtomicU8::new(100),
            active: AtomicBool::new(true),
            shutdown: AtomicBool::new(false),
            flush_gen: AtomicU64::new(2),
            pending_barrier_gen: AtomicU64::new(2),
            output_rate: AtomicU64::new(u64::from(AUDIO_SAMPLE_RATE)),
            queued_ms: Arc::new(AtomicU32::new(0)),
            device_broken: AtomicBool::new(false),
            wake: (Mutex::new(()), Condvar::new()),
            ring: Mutex::new(AudioJitterRing::new(AUDIO_SAMPLE_RATE)),
        });
        // Seed ring with a mid-decode stale Tab A frame to verify FlushBarrier clears it too
        shared.ring.lock().unwrap().push_stereo(&vec![0.9f32; 960 * 2]);
        let (tx, mut rx) = mpsc::channel(8);
        let stale_tab_a = SessionAudioPacket::PcmStereo48k {
            seq: 1,
            samples: Arc::from(vec![0.9f32; 960 * 2]),
        };
        let fresh_tab_b = SessionAudioPacket::PcmStereo48k {
            seq: 2,
            samples: Arc::from(vec![-0.25f32; 960 * 2]),
        };
        tx.try_send(stale_tab_a).unwrap();
        tx.try_send(SessionAudioPacket::FlushBarrier(2)).unwrap();
        tx.try_send(fresh_tab_b).unwrap();
        drop(tx);
        let mut loop_state = AudioPacketDecoderState::new(AUDIO_SAMPLE_RATE, 1).unwrap();
        while let Some(pkt) = rx.blocking_recv() {
            process_audio_queue_packet(pkt, &mut loop_state, &shared, &mut rx);
        }
        {
            let mut ring = shared.ring.lock().unwrap();
            assert_eq!(ring.len_samples(), 1920, "only Tab B packet should survive barrier");
            ring.push_stereo(&vec![-0.25f32; 960 * 2]); // reach prebuffer
            let [l, _] = ring.next_stereo_frame(1.0);
            assert!(l < 0.0, "expected negative Tab B sample, got {l}");
        }

        // Full-queue fallback drain (flush_gen > pending_barrier_gen): discards backlog & clears ring
        shared.flush_gen.store(3, Ordering::SeqCst);
        let (tx2, mut rx2) = mpsc::channel(4);
        tx2.try_send(SessionAudioPacket::Opus(make_pkt(&mut enc, 100))).unwrap();
        tx2.try_send(SessionAudioPacket::Opus(make_pkt(&mut enc, 101))).unwrap();
        drop(tx2);
        while let Some(pkt) = rx2.blocking_recv() {
            process_audio_queue_packet(pkt, &mut loop_state, &shared, &mut rx2);
        }
        assert_eq!(loop_state.seen_flush_gen, 3);
        assert_eq!(shared.ring.lock().unwrap().len_samples(), 0);
    }
}
