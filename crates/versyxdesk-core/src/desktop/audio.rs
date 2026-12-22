use crate::desktop::native_proto::NativeAudioFrame;
use rusty_opus::{Application, OpusDecoder, OpusEncoder};
use std::sync::Arc;

/// Unified audio packet handed from Versyx Native (Opus) or Direct RDP (`RDPSND` PCM)
/// into the client's shared low-latency `cpal` jitter buffer and playback engine.
#[derive(Debug, Clone)]
pub enum SessionAudioPacket {
    /// 48 kHz stereo 20 ms Opus packet from Versyx Native v2 (`0x15 AudioFrame`).
    Opus(NativeAudioFrame),
    /// Pre-decoded interleaved stereo `f32` PCM at 48 kHz (`AUDIO_SAMPLE_RATE`) from Direct RDP (`RDPSND`).
    PcmStereo48k {
        seq: u32,
        samples: Arc<[f32]>,
    },
    /// Internal session-switch / flush barrier queued by the local player to discard any stale
    /// packets already sitting in the bounded channel before a replacement session starts playing.
    FlushBarrier(u64),
}

impl SessionAudioPacket {
    pub fn seq(&self) -> u32 {
        match self {
            Self::Opus(frame) => frame.seq,
            Self::PcmStereo48k { seq, .. } => *seq,
            Self::FlushBarrier(_) => 0,
        }
    }

    pub fn as_opus(&self) -> Option<&NativeAudioFrame> {
        match self {
            Self::Opus(frame) => Some(frame),
            Self::PcmStereo48k { .. } | Self::FlushBarrier(_) => None,
        }
    }

    pub fn as_pcm_stereo_48k(&self) -> Option<(u32, &[f32])> {
        match self {
            Self::PcmStereo48k { seq, samples } => Some((*seq, samples.as_ref())),
            Self::Opus(_) | Self::FlushBarrier(_) => None,
        }
    }
}

impl From<NativeAudioFrame> for SessionAudioPacket {
    fn from(frame: NativeAudioFrame) -> Self {
        Self::Opus(frame)
    }
}

/// Canonical Versyx Native audio sample rate (48 kHz — native Opus fullband rate).
pub const AUDIO_SAMPLE_RATE: u32 = 48_000;
/// Canonical Versyx Native audio channel count (stereo).
pub const AUDIO_CHANNELS: u8 = 2;
/// Fixed Opus packet duration in milliseconds (20 ms = low latency, low packet overhead).
pub const AUDIO_FRAME_DURATION_MS: u32 = 20;
/// Samples per channel in one 20 ms frame at 48 kHz (`48_000 * 20 / 1000`).
pub const AUDIO_FRAME_SAMPLES_PER_CHANNEL: usize = 960;
/// Total interleaved f32 samples in one stereo 20 ms frame (`960 * 2`).
pub const AUDIO_FRAME_INTERLEAVED_SAMPLES: usize =
    AUDIO_FRAME_SAMPLES_PER_CHANNEL * AUDIO_CHANNELS as usize;
/// Target Opus bitrate for crisp desktop audio (music, video, notifications, calls).
pub const AUDIO_DEFAULT_BITRATE_BPS: i32 = 128_000;
/// Opus complexity level (0..=10; 6 balances high fidelity with very low host CPU).
pub const AUDIO_DEFAULT_COMPLEXITY: i32 = 6;
/// Maximum encoded Opus packet length we allocate/accept per 20 ms frame.
pub const MAX_AUDIO_OPUS_PACKET_BYTES: usize = 4_000;
/// Peak amplitude floor below which a frame is treated as silent (~ -80 dBFS).
pub const AUDIO_SILENCE_PEAK_THRESHOLD: f32 = 1e-4;

#[inline]
fn sanitize_sample(s: f32) -> f32 {
    if s.is_finite() {
        s.clamp(-1.0, 1.0)
    } else {
        0.0
    }
}

/// Pure-Rust Opus encoder for 48 kHz stereo 20 ms Versyx Native audio frames.
pub struct NativeAudioEncoder {
    encoder: OpusEncoder,
    scratch_pcm: Vec<f32>,
    packet_buf: Vec<u8>,
}

impl NativeAudioEncoder {
    pub fn new() -> Result<Self, String> {
        let mut encoder = OpusEncoder::new(
            AUDIO_SAMPLE_RATE as i32,
            AUDIO_CHANNELS as usize,
            Application::Audio,
        )
        .map_err(|e| format!("Failed creating Opus encoder: {e}"))?;
        encoder.bitrate_bps = AUDIO_DEFAULT_BITRATE_BPS;
        encoder.complexity = AUDIO_DEFAULT_COMPLEXITY;
        Ok(Self {
            encoder,
            scratch_pcm: vec![0.0; AUDIO_FRAME_INTERLEAVED_SAMPLES],
            packet_buf: vec![0u8; MAX_AUDIO_OPUS_PACKET_BYTES],
        })
    }

    /// Resets encoder predictive state (e.g. after a silence gap or host device change).
    pub fn reset(&mut self) -> Result<(), String> {
        let mut encoder = OpusEncoder::new(
            AUDIO_SAMPLE_RATE as i32,
            AUDIO_CHANNELS as usize,
            Application::Audio,
        )
        .map_err(|e| format!("Failed resetting Opus encoder: {e}"))?;
        encoder.bitrate_bps = AUDIO_DEFAULT_BITRATE_BPS;
        encoder.complexity = AUDIO_DEFAULT_COMPLEXITY;
        self.encoder = encoder;
        Ok(())
    }

    /// Encodes one interleaved stereo 48 kHz 20 ms `f32` PCM frame (`1920` samples) into Opus bytes.
    pub fn encode_frame(&mut self, pcm_interleaved_f32: &[f32]) -> Result<Vec<u8>, String> {
        if pcm_interleaved_f32.len() != AUDIO_FRAME_INTERLEAVED_SAMPLES {
            return Err(format!(
                "Expected {AUDIO_FRAME_INTERLEAVED_SAMPLES} interleaved samples, got {}",
                pcm_interleaved_f32.len()
            ));
        }
        for (dst, &src) in self.scratch_pcm.iter_mut().zip(pcm_interleaved_f32.iter()) {
            *dst = sanitize_sample(src);
        }
        let len = self
            .encoder
            .encode(
                &self.scratch_pcm,
                AUDIO_FRAME_SAMPLES_PER_CHANNEL,
                &mut self.packet_buf,
            )
            .map_err(|e| format!("Opus encode failed: {e}"))?;
        if len == 0 || len > MAX_AUDIO_OPUS_PACKET_BYTES {
            return Err(format!("Opus encoder produced invalid packet length: {len}"));
        }
        Ok(self.packet_buf[..len].to_vec())
    }
}

/// Pure-Rust Opus decoder for 48 kHz stereo 20 ms Versyx Native audio frames.
pub struct NativeAudioDecoder {
    decoder: OpusDecoder,
}

impl NativeAudioDecoder {
    pub fn new() -> Result<Self, String> {
        let decoder = OpusDecoder::new(AUDIO_SAMPLE_RATE as i32, AUDIO_CHANNELS as usize)
            .map_err(|e| format!("Failed creating Opus decoder: {e}"))?;
        Ok(Self { decoder })
    }

    /// Resets decoder state cleanly after a stream discontinuity or long silence gap.
    pub fn reset(&mut self) -> Result<(), String> {
        self.decoder = OpusDecoder::new(AUDIO_SAMPLE_RATE as i32, AUDIO_CHANNELS as usize)
            .map_err(|e| format!("Failed resetting Opus decoder: {e}"))?;
        Ok(())
    }

    /// Decodes a single Opus packet into interleaved stereo `f32` PCM (`out_pcm`), returning
    /// the number of decoded samples per channel.
    pub fn decode_frame(
        &mut self,
        opus_payload: &[u8],
        out_pcm: &mut Vec<f32>,
    ) -> Result<usize, String> {
        if opus_payload.is_empty() || opus_payload.len() > MAX_AUDIO_OPUS_PACKET_BYTES {
            out_pcm.clear();
            return Err(format!(
                "Invalid Opus payload length: {} bytes",
                opus_payload.len()
            ));
        }
        out_pcm.resize(AUDIO_FRAME_INTERLEAVED_SAMPLES, 0.0);
        let decoded = match self
            .decoder
            .decode(opus_payload, AUDIO_FRAME_SAMPLES_PER_CHANNEL, out_pcm)
        {
            Ok(n) => n,
            Err(e) => {
                out_pcm.clear();
                return Err(format!("Opus decode failed: {e}"));
            }
        };
        let total_samples = decoded.saturating_mul(AUDIO_CHANNELS as usize);
        out_pcm.truncate(total_samples);
        for s in out_pcm.iter_mut() {
            *s = sanitize_sample(*s);
        }
        Ok(decoded)
    }

    /// Runs Opus packet-loss concealment (PLC) for one missing 20 ms frame.
    pub fn decode_plc(&mut self, out_pcm: &mut Vec<f32>) -> Result<usize, String> {
        out_pcm.resize(AUDIO_FRAME_INTERLEAVED_SAMPLES, 0.0);
        let decoded = match self
            .decoder
            .decode(&[], AUDIO_FRAME_SAMPLES_PER_CHANNEL, out_pcm)
        {
            Ok(n) => n,
            Err(e) => {
                out_pcm.clear();
                return Err(format!("Opus PLC decode failed: {e}"));
            }
        };
        let total_samples = decoded.saturating_mul(AUDIO_CHANNELS as usize);
        out_pcm.truncate(total_samples);
        for s in out_pcm.iter_mut() {
            *s = sanitize_sample(*s);
        }
        Ok(decoded)
    }
}

/// Returns `true` if every sample in `pcm` sits below the silence noise floor (`~ -80 dBFS`).
pub fn is_block_silent(pcm: &[f32]) -> bool {
    pcm.iter()
        .all(|&s| !s.is_finite() || s.abs() < AUDIO_SILENCE_PEAK_THRESHOLD)
}

/// Decodes little-endian PCM bytes (`f32`, `i16`, packed 24-bit `i24`, or `i32`) into normalized `f32` samples.
pub fn decode_pcm_bytes_to_f32(
    bytes: &[u8],
    bits_per_sample: u16,
    is_float: bool,
    out: &mut Vec<f32>,
) -> Result<(), String> {
    out.clear();
    match (is_float, bits_per_sample) {
        (true, 32) => {
            let (chunks, _) = bytes.as_chunks::<4>();
            out.reserve(chunks.len());
            for chunk in chunks {
                let s = f32::from_le_bytes(*chunk);
                out.push(sanitize_sample(s));
            }
            Ok(())
        }
        (false, 16) => {
            let (chunks, _) = bytes.as_chunks::<2>();
            out.reserve(chunks.len());
            for chunk in chunks {
                let v = i16::from_le_bytes(*chunk);
                out.push((f32::from(v) / 32768.0).clamp(-1.0, 1.0));
            }
            Ok(())
        }
        (false, 24) => {
            let (chunks, _) = bytes.as_chunks::<3>();
            out.reserve(chunks.len());
            for chunk in chunks {
                // Sign-extend 24-bit signed little-endian integer into i32
                let raw = ((chunk[0] as i32) << 8)
                    | ((chunk[1] as i32) << 16)
                    | ((chunk[2] as i32) << 24);
                let signed = raw >> 8;
                out.push((signed as f32 / 8_388_608.0).clamp(-1.0, 1.0));
            }
            Ok(())
        }
        (false, 32) => {
            let (chunks, _) = bytes.as_chunks::<4>();
            out.reserve(chunks.len());
            for chunk in chunks {
                let v = i32::from_le_bytes(*chunk);
                out.push(((v as f64 / 2_147_483_648.0) as f32).clamp(-1.0, 1.0));
            }
            Ok(())
        }
        _ => Err(format!(
            "Unsupported PCM format: bits_per_sample={bits_per_sample}, is_float={is_float}"
        )),
    }
}

/// Converts interleaved multi-channel `f32` audio (`1`, `2`, `4`, `6`, `8`, or arbitrary channels)
/// into interleaved stereo `f32` audio.
pub fn mix_to_stereo_f32(input: &[f32], src_channels: usize, out_stereo: &mut Vec<f32>) {
    out_stereo.clear();
    if src_channels == 0 || input.is_empty() {
        return;
    }
    let frames = input.len() / src_channels;
    out_stereo.reserve(frames * 2);

    match src_channels {
        2 => {
            for frame in input.as_chunks::<2>().0 {
                out_stereo.push(sanitize_sample(frame[0]));
                out_stereo.push(sanitize_sample(frame[1]));
            }
        }
        1 => {
            for &s in input {
                let v = sanitize_sample(s);
                out_stereo.push(v);
                out_stereo.push(v);
            }
        }
        6 => {
            // Standard Windows 5.1 layout: FL, FR, FC, LFE, BL/SL, BR/SR
            const CENTER_GAIN: f32 = 0.707_106_77;
            const SURROUND_GAIN: f32 = 0.707_106_77;
            const NORM: f32 = 1.0 / (1.0 + CENTER_GAIN + SURROUND_GAIN);
            for frame in input.as_chunks::<6>().0 {
                let fl = sanitize_sample(frame[0]);
                let fr = sanitize_sample(frame[1]);
                let fc = sanitize_sample(frame[2]);
                let sl = sanitize_sample(frame[4]);
                let sr = sanitize_sample(frame[5]);
                let l = ((fl + CENTER_GAIN * fc + SURROUND_GAIN * sl) * NORM).clamp(-1.0, 1.0);
                let r = ((fr + CENTER_GAIN * fc + SURROUND_GAIN * sr) * NORM).clamp(-1.0, 1.0);
                out_stereo.push(l);
                out_stereo.push(r);
            }
        }
        8 => {
            // Standard Windows 7.1 layout: FL, FR, FC, LFE, BL, BR, SL, SR
            const CENTER_GAIN: f32 = 0.707_106_77;
            const SURROUND_GAIN: f32 = 0.707_106_77;
            const BACK_GAIN: f32 = 0.5;
            const NORM: f32 = 1.0 / (1.0 + CENTER_GAIN + SURROUND_GAIN + BACK_GAIN);
            for frame in input.as_chunks::<8>().0 {
                let fl = sanitize_sample(frame[0]);
                let fr = sanitize_sample(frame[1]);
                let fc = sanitize_sample(frame[2]);
                let bl = sanitize_sample(frame[4]);
                let br = sanitize_sample(frame[5]);
                let sl = sanitize_sample(frame[6]);
                let sr = sanitize_sample(frame[7]);
                let l = ((fl + CENTER_GAIN * fc + SURROUND_GAIN * sl + BACK_GAIN * bl) * NORM)
                    .clamp(-1.0, 1.0);
                let r = ((fr + CENTER_GAIN * fc + SURROUND_GAIN * sr + BACK_GAIN * br) * NORM)
                    .clamp(-1.0, 1.0);
                out_stereo.push(l);
                out_stereo.push(r);
            }
        }
        n => {
            // Generic multi-channel folddown: even channels -> left, odd channels -> right
            let left_count = n.div_ceil(2).max(1) as f32;
            let right_count = (n / 2).max(1) as f32;
            for frame in input.chunks_exact(n) {
                let mut l = 0.0f32;
                let mut r = 0.0f32;
                for (ch, &sample) in frame.iter().enumerate() {
                    let v = sanitize_sample(sample);
                    if ch % 2 == 0 {
                        l += v;
                    } else {
                        r += v;
                    }
                }
                out_stereo.push((l / left_count).clamp(-1.0, 1.0));
                out_stereo.push((r / right_count).clamp(-1.0, 1.0));
            }
        }
    }
}

/// Minimum / maximum sample rate accepted by `LinearStereoResampler` to guard against
/// pathological ratios or huge buffer reservations from malformed driver metadata.
pub const MIN_RESAMPLE_RATE_HZ: u32 = 8_000;
pub const MAX_RESAMPLE_RATE_HZ: u32 = 384_000;

/// Stateful streaming linear-interpolation resampler for interleaved stereo `f32` audio.
/// Preserves continuity across chunk boundaries without clicks.
pub struct LinearStereoResampler {
    src_rate: u32,
    dst_rate: u32,
    pos: f64,
    prev_frame: [f32; 2],
    has_prev: bool,
}

impl LinearStereoResampler {
    pub fn new(src_rate: u32, dst_rate: u32) -> Self {
        Self {
            src_rate: src_rate.clamp(MIN_RESAMPLE_RATE_HZ, MAX_RESAMPLE_RATE_HZ),
            dst_rate: dst_rate.clamp(MIN_RESAMPLE_RATE_HZ, MAX_RESAMPLE_RATE_HZ),
            pos: 0.0,
            prev_frame: [0.0, 0.0],
            has_prev: false,
        }
    }

    pub fn reset(&mut self) {
        self.pos = 0.0;
        self.prev_frame = [0.0, 0.0];
        self.has_prev = false;
    }

    pub fn src_rate(&self) -> u32 {
        self.src_rate
    }

    pub fn dst_rate(&self) -> u32 {
        self.dst_rate
    }

    /// Resamples interleaved stereo `input` (`src_rate`) and appends interleaved stereo samples
    /// at `dst_rate` into `out`.
    pub fn process_append(&mut self, input: &[f32], out: &mut Vec<f32>) {
        let in_frames = input.len() / 2;
        if in_frames == 0 {
            return;
        }
        if self.src_rate == self.dst_rate {
            out.reserve(in_frames * 2);
            for frame in input.as_chunks::<2>().0 {
                out.push(sanitize_sample(frame[0]));
                out.push(sanitize_sample(frame[1]));
            }
            self.prev_frame = [
                sanitize_sample(input[(in_frames - 1) * 2]),
                sanitize_sample(input[(in_frames - 1) * 2 + 1]),
            ];
            self.has_prev = true;
            return;
        }

        let step = self.src_rate as f64 / self.dst_rate as f64;
        if !self.has_prev {
            // Virtual index 0 = `prev_frame`, indices 1..=in_frames = `input[0..in_frames]`.
            // Starting `pos = 1.0` begins cleanly at `input[0]` with zero startup duplication
            // and remains exact even when the first chunk has `in_frames == 1`.
            self.prev_frame = [sanitize_sample(input[0]), sanitize_sample(input[1])];
            self.has_prev = true;
            self.pos = 1.0;
        }

        let total_span = in_frames as f64;
        let est_frames = ((total_span / step).ceil() as usize)
            .saturating_add(2)
            .min(in_frames.saturating_mul(64).saturating_add(16));
        out.reserve(est_frames.saturating_mul(2));

        while self.pos < total_span {
            let idx = self.pos.floor() as usize;
            let frac = (self.pos - idx as f64) as f32;
            let s0 = if idx == 0 {
                self.prev_frame
            } else {
                let i = (idx - 1).min(in_frames - 1);
                [sanitize_sample(input[i * 2]), sanitize_sample(input[i * 2 + 1])]
            };
            let s1 = {
                let i = idx.min(in_frames - 1);
                [sanitize_sample(input[i * 2]), sanitize_sample(input[i * 2 + 1])]
            };
            out.push(sanitize_sample(s0[0] + (s1[0] - s0[0]) * frac));
            out.push(sanitize_sample(s0[1] + (s1[1] - s0[1]) * frac));
            self.pos += step;
        }

        self.pos -= total_span;
        self.prev_frame = [
            sanitize_sample(input[(in_frames - 1) * 2]),
            sanitize_sample(input[(in_frames - 1) * 2 + 1]),
        ];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opus_encoder_decoder_roundtrip_reconstructs_sine_wave_and_plc() {
        let mut enc = NativeAudioEncoder::new().expect("encoder");
        let mut dec = NativeAudioDecoder::new().expect("decoder");

        // Feed 5 frames of 440 Hz stereo sine wave so Opus analysis & MDCT overlap warm up.
        let mut decoded = Vec::new();
        let mut peak = 0.0f32;
        let mut phase = 0.0f32;
        let freq = 440.0f32;
        let step = 2.0 * std::f32::consts::PI * freq / AUDIO_SAMPLE_RATE as f32;

        for _ in 0..5 {
            let mut pcm = Vec::with_capacity(AUDIO_FRAME_INTERLEAVED_SAMPLES);
            for _ in 0..AUDIO_FRAME_SAMPLES_PER_CHANNEL {
                let s = (phase).sin() * 0.5;
                pcm.push(s);
                pcm.push(-s);
                phase += step;
            }
            assert!(!is_block_silent(&pcm));
            let pkt = enc.encode_frame(&pcm).expect("encode");
            assert!(!pkt.is_empty());
            assert!(pkt.len() <= MAX_AUDIO_OPUS_PACKET_BYTES);

            let samples_per_ch = dec.decode_frame(&pkt, &mut decoded).expect("decode");
            assert_eq!(samples_per_ch, AUDIO_FRAME_SAMPLES_PER_CHANNEL);
            assert_eq!(decoded.len(), AUDIO_FRAME_INTERLEAVED_SAMPLES);
            for &v in &decoded {
                peak = peak.max(v.abs());
            }
        }
        assert!(peak > 0.2, "decoded sine wave peak too low: {peak}");

        // PLC concealment must produce a full frame without panicking.
        let plc_samples = dec.decode_plc(&mut decoded).expect("plc");
        assert_eq!(plc_samples, AUDIO_FRAME_SAMPLES_PER_CHANNEL);
        assert_eq!(decoded.len(), AUDIO_FRAME_INTERLEAVED_SAMPLES);

        // Corrupt / empty packets must return Err cleanly and clear `out_pcm`.
        assert!(dec.decode_frame(&[], &mut decoded).is_err());
        assert!(decoded.is_empty());
        decoded.extend_from_slice(&[0.5, -0.5]);
        assert!(dec.decode_frame(&[0xFF, 0x03], &mut decoded).is_err());
        assert!(decoded.is_empty());
    }

    #[test]
    fn silence_detector_flags_quiet_and_non_finite_frames() {
        let silent = vec![0.0f32; AUDIO_FRAME_INTERLEAVED_SAMPLES];
        assert!(is_block_silent(&silent));

        let quiet = vec![1e-5f32; AUDIO_FRAME_INTERLEAVED_SAMPLES];
        assert!(is_block_silent(&quiet));

        let non_finite = vec![f32::NAN, f32::INFINITY, 0.0];
        assert!(is_block_silent(&non_finite));

        let audible = vec![0.0, 0.02, -0.02];
        assert!(!is_block_silent(&audible));
    }

    #[test]
    fn decode_pcm_bytes_supports_f32_i16_i24_and_i32() {
        let mut out = Vec::new();

        // f32
        let f32_bytes: Vec<u8> = [0.5f32, -0.5, f32::NAN, 2.0]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        decode_pcm_bytes_to_f32(&f32_bytes, 32, true, &mut out).expect("f32");
        assert_eq!(out, vec![0.5, -0.5, 0.0, 1.0]);

        // i16
        let i16_bytes: Vec<u8> = [16384i16, -32768]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        decode_pcm_bytes_to_f32(&i16_bytes, 16, false, &mut out).expect("i16");
        assert!((out[0] - 0.5).abs() < 1e-4);
        assert!((out[1] + 1.0).abs() < 1e-4);

        // i24 (packed 3-byte: +0x400000 = +0.5, -0x800000 = -1.0)
        let i24_bytes = [0x00u8, 0x00, 0x40, 0x00, 0x00, 0x80];
        decode_pcm_bytes_to_f32(&i24_bytes, 24, false, &mut out).expect("i24");
        assert!((out[0] - 0.5).abs() < 1e-4);
        assert!((out[1] + 1.0).abs() < 1e-4);

        // i32
        let i32_bytes: Vec<u8> = [1_073_741_824i32, i32::MIN]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        decode_pcm_bytes_to_f32(&i32_bytes, 32, false, &mut out).expect("i32");
        assert!((out[0] - 0.5).abs() < 1e-4);
        assert!((out[1] + 1.0).abs() < 1e-4);

        // Unsupported
        assert!(decode_pcm_bytes_to_f32(&[0, 0], 8, false, &mut out).is_err());
    }

    #[test]
    fn mix_to_stereo_handles_mono_and_5point1_surround() {
        let mut out = Vec::new();
        mix_to_stereo_f32(&[0.25, -0.5], 1, &mut out);
        assert_eq!(out, vec![0.25, 0.25, -0.5, -0.5]);

        // 5.1 with strong center dialogue (FC = 1.0) must preserve equal energy in L and R.
        mix_to_stereo_f32(&[0.0, 0.0, 1.0, 0.0, 0.0, 0.0], 6, &mut out);
        assert_eq!(out.len(), 2);
        assert!((out[0] - out[1]).abs() < 1e-6);
        assert!(out[0] > 0.25 && out[0] < 0.35);
    }

    #[test]
    fn linear_stereo_resampler_converts_44100_to_48000_accurately() {
        let mut resampler = LinearStereoResampler::new(44_100, 48_000);
        // Feed 1 second of 44.1 kHz stereo audio in 441-frame (10 ms) chunks.
        let mut out = Vec::new();
        for chunk_idx in 0..100 {
            let mut block = Vec::with_capacity(441 * 2);
            for i in 0..441 {
                let t = (chunk_idx * 441 + i) as f32 / 44_100.0;
                let s = (2.0 * std::f32::consts::PI * 440.0 * t).sin() * 0.5;
                block.push(s);
                block.push(-s);
            }
            resampler.process_append(&block, &mut out);
        }
        let out_frames = out.len() / 2;
        assert!(
            (out_frames as i64 - 48_000).abs() <= 4,
            "unexpected resampled frame count: {out_frames}"
        );
        // Verify signal phase & continuity across chunk boundaries (440 Hz @ 48 kHz)
        let mut max_err = 0.0f32;
        for f in 0..out_frames.min(2000) {
            let expected = (2.0 * std::f32::consts::PI * 440.0 * (f as f32 / 48_000.0)).sin() * 0.5;
            max_err = max_err.max((out[f * 2] - expected).abs());
            assert!((out[f * 2] + out[f * 2 + 1]).abs() < 1e-5);
        }
        assert!(
            max_err < 0.02,
            "resampled sine phase/continuity error too large: {max_err}"
        );
    }

    #[test]
    fn linear_stereo_resampler_handles_downsampling_passthrough_one_frame_chunks_and_reset() {
        // 1. Downsample 96 kHz -> 48 kHz
        let mut down96 = LinearStereoResampler::new(96_000, 48_000);
        let mut out = Vec::new();
        let in96: Vec<f32> = (0..960)
            .flat_map(|i| {
                let s = (i as f32 / 960.0).min(1.0);
                [s, -s]
            })
            .collect();
        down96.process_append(&in96, &mut out);
        assert!((out.len() as i64 / 2 - 480).abs() <= 2);
        // No startup duplication: first output equals first input sample (0.0), second advances.
        assert!((out[0] - 0.0).abs() < 1e-6);
        assert!(out[2] > out[0]);

        // 2. Downsample 48 kHz -> 44.1 kHz
        let mut down44 = LinearStereoResampler::new(48_000, 44_100);
        let mut out44 = Vec::new();
        let in48 = vec![0.25f32; 4_800 * 2];
        down44.process_append(&in48, &mut out44);
        assert!((out44.len() as i64 / 2 - 4_410).abs() <= 3);

        // 3. Passthrough sanitizes NaN / out-of-range
        let mut pass = LinearStereoResampler::new(48_000, 48_000);
        let mut out_pass = Vec::new();
        pass.process_append(&[f32::NAN, 2.5, -2.5, 0.25], &mut out_pass);
        assert_eq!(out_pass, vec![0.0, 1.0, -1.0, 0.25]);

        // 4. 1-frame streaming chunks match bulk resampling & reset cleanly
        let mut one_by_one = LinearStereoResampler::new(44_100, 48_000);
        let mut out_1 = Vec::new();
        for i in 0..100 {
            let s = (i as f32 / 100.0) * 0.5;
            one_by_one.process_append(&[s, s], &mut out_1);
        }
        assert!((out_1.len() as i64 / 2 - 108).abs() <= 2);
        one_by_one.reset();
        let mut after_reset = Vec::new();
        one_by_one.process_append(&[0.5, -0.5, 0.5, -0.5], &mut after_reset);
        assert!((after_reset[0] - 0.5).abs() < 1e-6);
        assert!((after_reset[1] + 0.5).abs() < 1e-6);

        // 5. Zero / absurd sample rates clamp safely instead of huge allocations
        let clamped = LinearStereoResampler::new(0, 999_999);
        assert_eq!(clamped.src_rate(), MIN_RESAMPLE_RATE_HZ);
        assert_eq!(clamped.dst_rate(), MAX_RESAMPLE_RATE_HZ);
    }
}
