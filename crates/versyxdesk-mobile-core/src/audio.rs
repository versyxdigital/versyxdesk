use crate::error::MobileError;
use std::sync::{Arc, Mutex};
use versyxdesk_core::desktop::audio::{
    AUDIO_CHANNELS, AUDIO_FRAME_INTERLEAVED_SAMPLES, AUDIO_SAMPLE_RATE, NativeAudioDecoder,
};

struct DecoderInner {
    decoder: NativeAudioDecoder,
    pcm_buf: Vec<f32>,
}

/// Pure-Rust 48 kHz stereo Opus audio decoder with Packet Loss Concealment (PLC) for mobile
/// audio playback (`AVAudioEngine` on iOS, `AudioTrack` / `Oboe` on Android).
#[derive(uniffi::Object)]
pub struct MobileOpusDecoder {
    inner: Mutex<DecoderInner>,
}

#[uniffi::export]
impl MobileOpusDecoder {
    #[uniffi::constructor]
    pub fn new() -> Result<Arc<Self>, MobileError> {
        let decoder = NativeAudioDecoder::new().map_err(|message| MobileError::Codec { message })?;
        Ok(Arc::new(Self {
            inner: Mutex::new(DecoderInner {
                decoder,
                pcm_buf: Vec::with_capacity(AUDIO_FRAME_INTERLEAVED_SAMPLES),
            }),
        }))
    }

    /// Decodes a single 20 ms Opus packet into interleaved stereo 48 kHz `f32` PCM (`1920` samples).
    pub fn decode_frame(&self, opus_payload: Vec<u8>) -> Result<Vec<f32>, MobileError> {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let DecoderInner { decoder, pcm_buf } = &mut *guard;
        decoder
            .decode_frame(&opus_payload, pcm_buf)
            .map_err(|message| MobileError::Codec { message })?;
        Ok(pcm_buf.clone())
    }

    /// Generates one 20 ms Packet Loss Concealment (PLC) frame (`1920` interleaved stereo `f32`
    /// samples) when an Opus packet is lost or delayed on cellular/Wi-Fi networks.
    pub fn decode_plc(&self) -> Result<Vec<f32>, MobileError> {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let DecoderInner { decoder, pcm_buf } = &mut *guard;
        decoder
            .decode_plc(pcm_buf)
            .map_err(|message| MobileError::Codec { message })?;
        Ok(pcm_buf.clone())
    }

    /// Resets predictive Opus decoder state after a silence gap or stream switch.
    pub fn reset(&self) -> Result<(), MobileError> {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard
            .decoder
            .reset()
            .map_err(|message| MobileError::Codec { message })
    }

    pub fn sample_rate(&self) -> u32 {
        AUDIO_SAMPLE_RATE
    }

    pub fn channels(&self) -> u8 {
        AUDIO_CHANNELS
    }
}
