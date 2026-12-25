//! Zero-Re-Encode Session Video Recording (Pure-Rust MP4 / MKV Muxer).
//!
//! Directly remuxes incoming Versyx Native v2 H.264 / HEVC Annex-B video frames (`0x44`)
//! and 48 kHz stereo Opus audio packets (`0x15`) into standard ISO BMFF (`.mp4`) or
//! Matroska (`.mkv`) files at near-zero CPU overhead and O(1) streaming media memory.
//!
//! Key guarantees:
//! - **Zero idle overhead:** `RecordingTapSlot` checks a single `AtomicBool` on the hot path
//!   when inactive (zero mutex lock, zero frame clone) and guards attach/detach with a
//!   monotonic generation token.
//! - **Off-reactor I/O:** All muxing and file writes run on a dedicated OS thread draining a
//!   bounded `sync_channel` (`256` packets), never blocking Tokio workers or frame decoding.
//! - **Standards compliant:** Builds valid `avcC` (including High-profile tail bytes) and
//!   `hvcC` (requiring VPS/SPS/PPS with RBSP emulation-prevention unescaping), `OpusHead`
//!   (Matroska) / `dOps` + `edts`/`elst` pre-skip + `sgpd`/`sbgp` `'roll'` (ISO BMFF),
//!   64-bit `mdat` + `co64` (>4 GiB safe), exact `stts == mdhd == tkhd` durations, full
//!   DTX-aligned Opus silence framing for MP4 A/V sync across long quiet periods, and
//!   Matroska `SeekHead` + keyframe `Cues` for instant seeking.
//! - **Safe filesystem hygiene:** Validates the entire directory chain against symlinks /
//!   NTFS junctions *before* `create_dir_all`, creates collision-safe files exclusively
//!   (`create_new(true)`), validates opened file handles via `validate_opened_regular_file_in_dir`,
//!   auto-finalizes on monitor/codec/resolution/parameter-set change or disconnect, drains
//!   buffered tail frames on stop, and deletes 0-frame files on abort or frame-1 write error.

use crate::desktop::audio::{
    AUDIO_CHANNELS, AUDIO_FRAME_DURATION_MS, AUDIO_FRAME_INTERLEAVED_SAMPLES,
    AUDIO_FRAME_SAMPLES_PER_CHANNEL, AUDIO_SAMPLE_RATE, NativeAudioEncoder,
};
use crate::desktop::native_proto::{
    ActiveVideoCodec, MAX_NATIVE_FB_HEIGHT, MAX_NATIVE_FB_WIDTH,
    validate_dir_chain_no_disallowed_reparse, validate_opened_regular_file_in_dir,
};
use crate::store::config::resolve_data_dir;
use crate::types::{SessionRecordingFormat, SessionRecordingOptions, SessionRecordingStatus};
use chrono::Utc;
use std::fs::{self, File, OpenOptions};
use std::io::{BufWriter, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const RECORDING_CHANNEL_CAPACITY: usize = 256;
/// Safety cap on MP4 sample index entries (~4.6 hours @ 60 FPS video or ~5.5 hours @ 50 fps audio).
const MAX_MP4_SAMPLES_PER_TRACK: usize = 1_000_000;
/// Maximum Cluster span in MKV before forcing a new Cluster (i16 relative timecode max is 32,767 ms).
const MKV_MAX_CLUSTER_SPAN_MS: u64 = 28_000;
/// Reserved header bytes right after Matroska `Segment` header for in-place `SeekHead` + `Void` padding.
const MKV_SEEKHEAD_RESERVE_BYTES: usize = 80;
/// Opus standard pre-skip at 48 kHz (6.5 ms = 312 samples).
const OPUS_PRE_SKIP_SAMPLES: u16 = 312;
/// Opus codec delay in nanoseconds (312 / 48,000 s = 6,500,000 ns).
const OPUS_CODEC_DELAY_NS: u64 = 6_500_000;
/// Opus seek pre-roll in nanoseconds (80 ms = 4 × 20 ms frames).
const OPUS_SEEK_PREROLL_NS: u64 = 80_000_000;
/// DTX silence gap threshold in MP4 before filling silent 20 ms Opus frames.
/// Host WASAPI DTX engages after 200 ms (`10` frames), so `120 ms` ignores normal WAN jitter
/// while still accurately filling real silence gaps.
const MP4_DTX_GAP_THRESHOLD_MS: u64 = 120;
/// Fixed tail duration (ms) for the final MP4 video sample (~60 FPS) so `stts` never exaggerates
/// static desktop pauses and always equals `mdhd.duration` / `tkhd.duration`.
const MP4_FINAL_VIDEO_SAMPLE_DURATION_MS: u32 = 16;

static PENDING_FINALIZERS: LazyLock<Mutex<Vec<JoinHandle<()>>>> =
    LazyLock::new(|| Mutex::new(Vec::new()));

/// Spawns a tracked background thread to finalize a recording on async disconnect/dispose so
/// graceful application shutdown (`wait_for_pending_recording_finalizers`) never truncates MP4/MKV.
pub fn spawn_tracked_recording_finalizer<F>(name: &str, f: F)
where
    F: FnOnce() + Send + 'static,
{
    let handle = std::thread::Builder::new().name(name.to_string()).spawn(f);
    if let Ok(h) = handle
        && let Ok(mut guard) = PENDING_FINALIZERS.lock()
    {
        guard.retain(|existing| !existing.is_finished());
        guard.push(h);
    }
}

/// Joins all in-flight background recording finalizer threads before process exit.
pub fn wait_for_pending_recording_finalizers() {
    let handles: Vec<JoinHandle<()>> = {
        let mut guard = PENDING_FINALIZERS
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        std::mem::take(&mut *guard)
    };
    for h in handles {
        let _ = h.join();
    }
}

/// Raw media packet tapped straight from the Versyx Native v2 wire reader before decoding.
#[derive(Debug, Clone)]
pub enum RecordedMediaPacket {
    Video {
        monitor_index: u32,
        codec: ActiveVideoCodec,
        width: u32,
        height: u32,
        is_keyframe: bool,
        arrived_at: Instant,
        data: Vec<u8>,
    },
    Audio {
        sample_rate: u32,
        channels: u8,
        arrived_at: Instant,
        data: Vec<u8>,
    },
}

struct TapInner {
    generation: u64,
    tx: Option<mpsc::SyncSender<RecordedMediaPacket>>,
    include_audio: bool,
    dropped_packets: Arc<AtomicU64>,
}

/// Lock-minimal, generation-guarded, connection-scoped tap connecting `direct_native` to an active
/// session recorder. When idle (`active == false`), `try_push_video` / `try_push_audio` return in
/// 1 acquire atomic load with zero locking and zero allocation.
#[derive(Clone)]
pub struct RecordingTapSlot {
    active: Arc<AtomicBool>,
    include_audio: Arc<AtomicBool>,
    inner: Arc<Mutex<TapInner>>,
    conn_gate: Option<(Arc<AtomicU64>, u64)>,
}

impl Default for RecordingTapSlot {
    fn default() -> Self {
        Self::new()
    }
}

impl RecordingTapSlot {
    pub fn new() -> Self {
        Self {
            active: Arc::new(AtomicBool::new(false)),
            include_audio: Arc::new(AtomicBool::new(false)),
            inner: Arc::new(Mutex::new(TapInner {
                generation: 0,
                tx: None,
                include_audio: false,
                dropped_packets: Arc::new(AtomicU64::new(0)),
            })),
            conn_gate: None,
        }
    }

    pub fn scoped(&self, active_conn_id: Arc<AtomicU64>, expected_conn_id: u64) -> Self {
        Self {
            active: self.active.clone(),
            include_audio: self.include_audio.clone(),
            inner: self.inner.clone(),
            conn_gate: Some((active_conn_id, expected_conn_id)),
        }
    }

    #[inline]
    pub fn is_active(&self) -> bool {
        if !self.active.load(Ordering::Acquire) {
            return false;
        }
        if let Some((ref active_conn, expected)) = self.conn_gate
            && active_conn.load(Ordering::Acquire) != expected
        {
            return false;
        }
        true
    }

    #[inline]
    pub fn wants_audio(&self) -> bool {
        self.is_active() && self.include_audio.load(Ordering::Acquire)
    }

    /// Attaches a new recording channel and returns its monotonic generation token.
    pub fn attach(
        &self,
        tx: mpsc::SyncSender<RecordedMediaPacket>,
        include_audio: bool,
        dropped_packets: Arc<AtomicU64>,
    ) -> u64 {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.generation = guard.generation.wrapping_add(1).max(1);
        guard.tx = Some(tx);
        guard.include_audio = include_audio;
        guard.dropped_packets = dropped_packets;
        self.include_audio.store(include_audio, Ordering::Release);
        self.active.store(true, Ordering::Release);
        guard.generation
    }

    /// Detaches ONLY if `expected_gen` still owns the tap (preventing a stale/dropped recorder
    /// from detaching a replacement recorder's live channel).
    pub fn detach_if_gen(&self, expected_gen: u64) -> bool {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if guard.generation != expected_gen {
            return false;
        }
        self.active.store(false, Ordering::Release);
        self.include_audio.store(false, Ordering::Release);
        guard.tx = None;
        guard.include_audio = false;
        true
    }

    /// Unconditionally detaches any attached recorder (used on session disconnect / dispose).
    pub fn detach_any(&self) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        self.active.store(false, Ordering::Release);
        self.include_audio.store(false, Ordering::Release);
        guard.tx = None;
        guard.include_audio = false;
    }

    #[inline]
    fn conn_gate_matches(&self) -> bool {
        match self.conn_gate {
            Some((ref active_conn, expected)) => active_conn.load(Ordering::Acquire) == expected,
            None => true,
        }
    }

    pub fn try_push_video(
        &self,
        monitor_index: u32,
        codec: ActiveVideoCodec,
        width: u32,
        height: u32,
        is_keyframe: bool,
        data: &[u8],
    ) {
        if !self.is_active() || data.is_empty() {
            return;
        }
        if let Ok(guard) = self.inner.lock() {
            if !self.conn_gate_matches() {
                return;
            }
            if let Some(ref tx) = guard.tx {
                let pkt = RecordedMediaPacket::Video {
                    monitor_index,
                    codec,
                    width,
                    height,
                    is_keyframe,
                    arrived_at: Instant::now(),
                    data: data.to_vec(),
                };
                if let Err(mpsc::TrySendError::Full(_)) = tx.try_send(pkt) {
                    guard.dropped_packets.fetch_add(1, Ordering::Relaxed);
                }
            }
        }
    }

    pub fn try_push_audio(&self, sample_rate: u32, channels: u8, data: &[u8]) {
        if !self.wants_audio() || data.is_empty() {
            return;
        }
        if let Ok(guard) = self.inner.lock() {
            if !self.conn_gate_matches() {
                return;
            }
            if guard.include_audio
                && let Some(ref tx) = guard.tx
            {
                let pkt = RecordedMediaPacket::Audio {
                    sample_rate,
                    channels,
                    arrived_at: Instant::now(),
                    data: data.to_vec(),
                };
                if let Err(mpsc::TrySendError::Full(_)) = tx.try_send(pkt) {
                    guard.dropped_packets.fetch_add(1, Ordering::Relaxed);
                }
            }
        }
    }
}

// ==================== Annex-B NAL & Codec Config Parsers ====================

/// Splits an Annex-B bitstream (`00 00 01` or `00 00 00 01` start codes) into individual NAL slices,
/// stripping trailing Annex-B `zero_byte` padding (`0x00`) per ITU-T H.264/H.265 Annex B.
pub fn split_annex_b_nals(data: &[u8]) -> Vec<&[u8]> {
    let mut nals = Vec::new();
    let len = data.len();
    let mut i = 0usize;
    let mut current_start: Option<usize> = None;

    while i < len {
        let sc_len = if i + 3 < len
            && data[i] == 0
            && data[i + 1] == 0
            && data[i + 2] == 0
            && data[i + 3] == 1
        {
            Some(4)
        } else if i + 2 < len && data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 1 {
            Some(3)
        } else {
            None
        };

        if let Some(sc) = sc_len {
            if let Some(start) = current_start {
                let mut end = i;
                while end > start && data[end - 1] == 0 {
                    end -= 1;
                }
                if end > start {
                    nals.push(&data[start..end]);
                }
            }
            i += sc;
            current_start = Some(i);
        } else {
            i += 1;
        }
    }

    if let Some(start) = current_start {
        let mut end = len;
        while end > start && data[end - 1] == 0 {
            end -= 1;
        }
        if end > start {
            nals.push(&data[start..end]);
        }
    }
    nals
}

/// Removes H.264 / HEVC emulation-prevention `0x03` bytes (`00 00 03` -> `00 00`).
pub fn unescape_rbsp(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut zeros = 0u8;
    for &b in bytes {
        if zeros >= 2 && b == 0x03 {
            zeros = 0;
            continue;
        }
        out.push(b);
        if b == 0 {
            zeros = zeros.saturating_add(1);
        } else {
            zeros = 0;
        }
    }
    out
}

/// Builds an ISO/IEC 14496-15 `AVCDecoderConfigurationRecord` (`avcC`) from H.264 SPS & PPS NALs,
/// including the 4-byte High-profile extension (`chroma_format`, bit depths, `numOfSpsExt`)
/// required by ISO/IEC 14496-15 §5.3.3.1.2 for profiles `100`, `110`, `122`, and `144`.
pub fn build_avcc(sps_list: &[Vec<u8>], pps_list: &[Vec<u8>]) -> Result<Vec<u8>, String> {
    let first_sps = sps_list
        .first()
        .ok_or_else(|| "Missing H.264 SPS NAL unit".to_string())?;
    if first_sps.len() < 4 {
        return Err("H.264 SPS NAL unit is too short (< 4 bytes)".into());
    }
    if pps_list.is_empty() {
        return Err("Missing H.264 PPS NAL unit".into());
    }
    let sps_count = sps_list.len().min(31);
    let pps_count = pps_list.len().min(255);
    let profile_idc = first_sps[1];

    let mut out = Vec::with_capacity(64);
    out.push(1); // configurationVersion
    out.push(profile_idc); // AVCProfileIndication
    out.push(first_sps[2]); // profile_compatibility
    out.push(first_sps[3]); // AVCLevelIndication
    out.push(0xFF); // 6 reserved '1' bits + lengthSizeMinusOne = 3 (4-byte NAL length)
    out.push(0xE0 | (sps_count as u8));
    for sps in sps_list.iter().take(sps_count) {
        let len = u16::try_from(sps.len())
            .map_err(|_| "H.264 SPS NAL exceeds 65535 bytes".to_string())?;
        out.extend_from_slice(&len.to_be_bytes());
        out.extend_from_slice(sps);
    }
    out.push(pps_count as u8);
    for pps in pps_list.iter().take(pps_count) {
        let len = u16::try_from(pps.len())
            .map_err(|_| "H.264 PPS NAL exceeds 65535 bytes".to_string())?;
        out.extend_from_slice(&len.to_be_bytes());
        out.extend_from_slice(pps);
    }
    if matches!(profile_idc, 100 | 110 | 122 | 144) {
        // reserved(6)=111111 + chroma_format(2)=1 (4:2:0)
        // reserved(5)=11111 + bit_depth_luma_minus8(3)=0 (8-bit)
        // reserved(5)=11111 + bit_depth_chroma_minus8(3)=0 (8-bit)
        // numOfSequenceParameterSetExt = 0
        out.extend_from_slice(&[0xFD, 0xF8, 0xF8, 0x00]);
    }
    Ok(out)
}

#[derive(Debug, Clone, Copy)]
struct HevcProfileTierLevel {
    profile_space: u8,
    tier_flag: u8,
    profile_idc: u8,
    profile_compat_flags: u32,
    constraint_indicator_flags: [u8; 6],
    level_idc: u8,
    max_sub_layers_minus1: u8,
    temporal_id_nested: u8,
}

impl Default for HevcProfileTierLevel {
    fn default() -> Self {
        Self {
            profile_space: 0,
            tier_flag: 0,
            profile_idc: 1, // Main
            profile_compat_flags: 0x6000_0000,
            constraint_indicator_flags: [0x90, 0x00, 0x00, 0x00, 0x00, 0x00],
            level_idc: 120, // Level 4.0
            max_sub_layers_minus1: 0,
            temporal_id_nested: 1,
        }
    }
}

fn parse_hevc_sps_ptl(sps_nal: &[u8]) -> HevcProfileTierLevel {
    if sps_nal.len() < 15 {
        return HevcProfileTierLevel::default();
    }
    let rbsp = unescape_rbsp(&sps_nal[2..]);
    if rbsp.len() < 13 {
        return HevcProfileTierLevel::default();
    }
    let max_sub_layers_minus1 = (rbsp[0] >> 1) & 0x07;
    let temporal_id_nested = rbsp[0] & 0x01;
    let profile_space = (rbsp[1] >> 6) & 0x03;
    let tier_flag = (rbsp[1] >> 5) & 0x01;
    let profile_idc = rbsp[1] & 0x1F;
    let profile_compat_flags = u32::from_be_bytes([rbsp[2], rbsp[3], rbsp[4], rbsp[5]]);
    let constraint_indicator_flags = [rbsp[6], rbsp[7], rbsp[8], rbsp[9], rbsp[10], rbsp[11]];
    let level_idc = rbsp[12];
    HevcProfileTierLevel {
        profile_space,
        tier_flag,
        profile_idc,
        profile_compat_flags,
        constraint_indicator_flags,
        level_idc,
        max_sub_layers_minus1,
        temporal_id_nested,
    }
}

/// Builds an ISO/IEC 14496-15 `HEVCDecoderConfigurationRecord` (`hvcC`) from HEVC VPS/SPS/PPS NALs.
/// Requires all three parameter-set arrays (VPS, SPS, PPS) so the container never locks incomplete config.
pub fn build_hvcc(
    vps_list: &[Vec<u8>],
    sps_list: &[Vec<u8>],
    pps_list: &[Vec<u8>],
) -> Result<Vec<u8>, String> {
    if vps_list.is_empty() {
        return Err("Missing HEVC VPS NAL unit".into());
    }
    let first_sps = sps_list
        .first()
        .ok_or_else(|| "Missing HEVC SPS NAL unit".to_string())?;
    if pps_list.is_empty() {
        return Err("Missing HEVC PPS NAL unit".into());
    }
    let ptl = parse_hevc_sps_ptl(first_sps);
    let arrays: [(u8, &[Vec<u8>]); 3] = [(32, vps_list), (33, sps_list), (34, pps_list)];

    let mut out = Vec::with_capacity(128);
    out.push(1); // configurationVersion
    out.push(
        ((ptl.profile_space & 0x03) << 6)
            | ((ptl.tier_flag & 0x01) << 5)
            | (ptl.profile_idc & 0x1F),
    );
    out.extend_from_slice(&ptl.profile_compat_flags.to_be_bytes());
    out.extend_from_slice(&ptl.constraint_indicator_flags);
    out.push(ptl.level_idc);
    out.extend_from_slice(&0xF000u16.to_be_bytes()); // min_spatial_segmentation_idc = 0
    out.push(0xFC); // parallelismType = 0
    out.push(0xFD); // chromaFormat = 1 (4:2:0)
    out.push(0xF8); // bitDepthLumaMinus8 = 0 (8-bit)
    out.push(0xF8); // bitDepthChromaMinus8 = 0 (8-bit)
    out.extend_from_slice(&0u16.to_be_bytes()); // avgFrameRate = 0 (variable)
    let num_temporal_layers = (ptl.max_sub_layers_minus1 + 1).min(7);
    out.push(((num_temporal_layers & 0x07) << 3) | ((ptl.temporal_id_nested & 0x01) << 2) | 0x03);
    out.push(arrays.len() as u8);

    for (nal_type, list) in arrays {
        out.push(0x80 | (nal_type & 0x3F)); // array_completeness=1
        let count = u16::try_from(list.len()).unwrap_or(u16::MAX);
        out.extend_from_slice(&count.to_be_bytes());
        for nal in list.iter().take(count as usize) {
            let len = u16::try_from(nal.len())
                .map_err(|_| "HEVC parameter-set NAL exceeds 65535 bytes".to_string())?;
            out.extend_from_slice(&len.to_be_bytes());
            out.extend_from_slice(nal);
        }
    }
    Ok(out)
}

/// Builds a 19-byte RFC 7845 `OpusHead` header for Matroska `CodecPrivate`.
pub fn build_opus_head_mkv(sample_rate: u32, channels: u8) -> [u8; 19] {
    let mut out = [0u8; 19];
    out[0..8].copy_from_slice(b"OpusHead");
    out[8] = 1; // version
    out[9] = channels.max(1);
    out[10..12].copy_from_slice(&OPUS_PRE_SKIP_SAMPLES.to_le_bytes());
    out[12..16].copy_from_slice(&sample_rate.to_le_bytes());
    out[16..18].copy_from_slice(&0i16.to_le_bytes()); // output gain
    out[18] = 0; // channel mapping family 0 (mono/stereo)
    out
}

/// Builds an 11-byte ISO BMFF `dOps` payload for MP4 `Opus` sample entries.
pub fn build_opus_dops_mp4(sample_rate: u32, channels: u8) -> [u8; 11] {
    let mut out = [0u8; 11];
    out[0] = 0; // Version (ISO BMFF Opus spec v0.1.3)
    out[1] = channels.max(1);
    out[2..4].copy_from_slice(&OPUS_PRE_SKIP_SAMPLES.to_be_bytes());
    out[4..8].copy_from_slice(&sample_rate.to_be_bytes());
    out[8..10].copy_from_slice(&0i16.to_be_bytes()); // OutputGain
    out[10] = 0; // ChannelMappingFamily
    out
}

struct ParsedVideoAccessUnit {
    sample_bytes: Vec<u8>,
    is_keyframe: bool,
    vps: Vec<Vec<u8>>,
    sps: Vec<Vec<u8>>,
    pps: Vec<Vec<u8>>,
}

fn parse_video_access_unit(
    codec: ActiveVideoCodec,
    annex_b: &[u8],
    hint_keyframe: bool,
) -> ParsedVideoAccessUnit {
    let nals = split_annex_b_nals(annex_b);
    let mut sample_bytes = Vec::with_capacity(annex_b.len().saturating_add(16));
    let mut vps = Vec::new();
    let mut sps = Vec::new();
    let mut pps = Vec::new();
    let mut found_idr = false;

    for nal in nals {
        if nal.is_empty() {
            continue;
        }
        match codec {
            ActiveVideoCodec::H264 => {
                let nal_type = nal[0] & 0x1F;
                match nal_type {
                    7 => sps.push(nal.to_vec()),
                    8 => pps.push(nal.to_vec()),
                    9 => continue, // AUD
                    _ => {
                        if nal_type == 5 {
                            found_idr = true;
                        }
                        if let Ok(nlen) = u32::try_from(nal.len()) {
                            sample_bytes.extend_from_slice(&nlen.to_be_bytes());
                            sample_bytes.extend_from_slice(nal);
                        }
                    }
                }
            }
            ActiveVideoCodec::Hevc => {
                if nal.len() < 2 {
                    continue;
                }
                let nal_type = (nal[0] >> 1) & 0x3F;
                match nal_type {
                    32 => vps.push(nal.to_vec()),
                    33 => sps.push(nal.to_vec()),
                    34 => pps.push(nal.to_vec()),
                    35 => continue, // AUD
                    _ => {
                        if matches!(nal_type, 19..=21) {
                            found_idr = true;
                        }
                        if let Ok(nlen) = u32::try_from(nal.len()) {
                            sample_bytes.extend_from_slice(&nlen.to_be_bytes());
                            sample_bytes.extend_from_slice(nal);
                        }
                    }
                }
            }
            ActiveVideoCodec::Tiles => {}
        }
    }

    ParsedVideoAccessUnit {
        sample_bytes,
        is_keyframe: hint_keyframe || found_idr,
        vps,
        sps,
        pps,
    }
}

// ==================== Streaming Matroska (MKV) Muxer ====================

fn ebml_write_id(out: &mut Vec<u8>, id: u32) {
    if id <= 0xFF {
        out.push(id as u8);
    } else if id <= 0xFFFF {
        out.extend_from_slice(&(id as u16).to_be_bytes());
    } else if id <= 0xFF_FFFF {
        out.push(((id >> 16) & 0xFF) as u8);
        out.push(((id >> 8) & 0xFF) as u8);
        out.push((id & 0xFF) as u8);
    } else {
        out.extend_from_slice(&id.to_be_bytes());
    }
}

fn ebml_write_vint(out: &mut Vec<u8>, val: u64) {
    if val < 0x7F {
        out.push(0x80 | (val as u8));
    } else if val < 0x3FFF {
        let v = (0x4000u16 | (val as u16)).to_be_bytes();
        out.extend_from_slice(&v);
    } else if val < 0x1F_FFFF {
        let v = 0x20_0000u32 | (val as u32);
        out.push(((v >> 16) & 0xFF) as u8);
        out.push(((v >> 8) & 0xFF) as u8);
        out.push((v & 0xFF) as u8);
    } else if val < 0x0FFF_FFFF {
        let v = (0x1000_0000u32 | (val as u32)).to_be_bytes();
        out.extend_from_slice(&v);
    } else {
        ebml_write_vint8(out, val);
    }
}

fn ebml_write_vint8(out: &mut Vec<u8>, val: u64) {
    let masked = (val & 0x00FF_FFFF_FFFF_FFFF).min(0x00FF_FFFF_FFFF_FFFE);
    let encoded = 0x0100_0000_0000_0000u64 | masked;
    out.extend_from_slice(&encoded.to_be_bytes());
}

fn ebml_elem_bytes(out: &mut Vec<u8>, id: u32, payload: &[u8]) {
    ebml_write_id(out, id);
    ebml_write_vint(out, payload.len() as u64);
    out.extend_from_slice(payload);
}

fn ebml_elem_uint(out: &mut Vec<u8>, id: u32, val: u64) {
    let bytes = val.to_be_bytes();
    let first_nz = bytes.iter().position(|&b| b != 0).unwrap_or(7);
    ebml_elem_bytes(out, id, &bytes[first_nz..]);
}

fn ebml_elem_f64(out: &mut Vec<u8>, id: u32, val: f64) {
    ebml_elem_bytes(out, id, &val.to_be_bytes());
}

fn ebml_elem_str(out: &mut Vec<u8>, id: u32, s: &str) {
    ebml_elem_bytes(out, id, s.as_bytes());
}

const EBML_UNKNOWN_SIZE_8: [u8; 8] = [0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF];

fn build_mkv_seekhead_slot(
    info_rel: u64,
    tracks_rel: u64,
    cues_rel: Option<u64>,
) -> Option<[u8; MKV_SEEKHEAD_RESERVE_BYTES]> {
    let mut entries = Vec::with_capacity(64);
    let mut push_seek = |target_id: u32, rel_pos: u64| {
        let mut seek_body = Vec::with_capacity(18);
        let mut id_bytes = Vec::with_capacity(4);
        ebml_write_id(&mut id_bytes, target_id);
        ebml_elem_bytes(&mut seek_body, 0x53AB, &id_bytes); // SeekID
        ebml_elem_uint(&mut seek_body, 0x53AC, rel_pos); // SeekPosition
        ebml_elem_bytes(&mut entries, 0x4DBB, &seek_body); // Seek
    };
    push_seek(0x1549A966, info_rel);
    push_seek(0x1654AE6B, tracks_rel);
    if let Some(cues_pos) = cues_rel {
        push_seek(0x1C53BB6B, cues_pos);
    }

    let mut elem = Vec::with_capacity(MKV_SEEKHEAD_RESERVE_BYTES);
    ebml_elem_bytes(&mut elem, 0x114D9B74, &entries); // SeekHead

    if elem.len() > MKV_SEEKHEAD_RESERVE_BYTES {
        return None;
    }
    let rem = MKV_SEEKHEAD_RESERVE_BYTES - elem.len();
    if rem == 1 {
        // Cannot form a 1-byte EBML Void element (minimum is 2 bytes: 0xEC 0x80).
        return None;
    }
    if rem >= 2 {
        let void_payload_len = rem - 2;
        elem.push(0xEC); // Void ID
        elem.push(0x80 | (void_payload_len as u8));
        elem.resize(MKV_SEEKHEAD_RESERVE_BYTES, 0);
    }
    let mut fixed = [0u8; MKV_SEEKHEAD_RESERVE_BYTES];
    fixed.copy_from_slice(&elem);
    Some(fixed)
}

pub struct MkvMuxer {
    writer: BufWriter<File>,
    bytes_written: u64,
    segment_size_pos: u64,
    segment_data_start: u64,
    seekhead_pos: u64,
    info_rel_pos: u64,
    tracks_rel_pos: u64,
    duration_val_pos: u64,
    include_audio: bool,
    open_cluster: Option<OpenMkvCluster>,
    cues: Vec<(u64, u64)>, // (timestamp_ms, relative_cluster_offset_from_segment_data)
    last_pts_ms: u64,
    finished: bool,
}

struct OpenMkvCluster {
    size_pos: u64,
    data_start: u64,
    timecode_ms: u64,
    has_video_cue: bool,
}

impl MkvMuxer {
    pub fn start(
        file: File,
        codec: ActiveVideoCodec,
        width: u32,
        height: u32,
        codec_private: &[u8],
        include_audio: bool,
    ) -> Result<Self, String> {
        let mut writer = BufWriter::with_capacity(64 * 1024, file);
        let mut header = Vec::with_capacity(512 + MKV_SEEKHEAD_RESERVE_BYTES);

        // 1. EBML Header (0x1A45DFA3)
        let mut ebml_body = Vec::with_capacity(64);
        ebml_elem_uint(&mut ebml_body, 0x4286, 1); // EBMLVersion
        ebml_elem_uint(&mut ebml_body, 0x42F7, 1); // EBMLReadVersion
        ebml_elem_uint(&mut ebml_body, 0x42F2, 4); // EBMLMaxIDLength
        ebml_elem_uint(&mut ebml_body, 0x42F3, 8); // EBMLMaxSizeLength
        ebml_elem_str(&mut ebml_body, 0x4282, "matroska"); // DocType
        ebml_elem_uint(&mut ebml_body, 0x4287, 4); // DocTypeVersion
        ebml_elem_uint(&mut ebml_body, 0x4285, 2); // DocTypeReadVersion
        ebml_elem_bytes(&mut header, 0x1A45DFA3, &ebml_body);

        // 2. Segment (0x18538067) with 8-byte patchable size placeholder
        ebml_write_id(&mut header, 0x18538067);
        let segment_size_pos = header.len() as u64;
        header.extend_from_slice(&EBML_UNKNOWN_SIZE_8);
        let segment_data_start = header.len() as u64;

        // 3. Reserved Void slot for SeekHead (patched in-place during finish() so players find Cues)
        let seekhead_pos = header.len() as u64;
        header.push(0xEC); // Void ID
        header.push(0x80 | ((MKV_SEEKHEAD_RESERVE_BYTES - 2) as u8));
        header.resize(header.len() + (MKV_SEEKHEAD_RESERVE_BYTES - 2), 0);

        // 4. Segment Info (0x1549A966)
        let info_rel_pos = (header.len() as u64).saturating_sub(segment_data_start);
        let mut info_body = Vec::with_capacity(128);
        ebml_elem_uint(&mut info_body, 0x2AD7B1, 1_000_000); // TimestampScale = 1ms
        ebml_elem_str(&mut info_body, 0x4D80, "VersyxDesk"); // MuxingApp
        ebml_elem_str(&mut info_body, 0x5741, "VersyxDesk"); // WritingApp
        // Duration (0x4489): 2-byte ID + 1-byte size (0x88) + 8-byte f64
        let duration_rel_offset = info_body.len() + 3;
        ebml_elem_f64(&mut info_body, 0x4489, 0.0);

        ebml_write_id(&mut header, 0x1549A966);
        ebml_write_vint(&mut header, info_body.len() as u64);
        let info_body_start = header.len();
        header.extend_from_slice(&info_body);
        let duration_val_pos = (info_body_start + duration_rel_offset) as u64;

        // 5. Tracks (0x1654AE6B)
        let tracks_rel_pos = (header.len() as u64).saturating_sub(segment_data_start);
        let mut tracks_body = Vec::with_capacity(256 + codec_private.len());
        // Track 1: Video
        let mut v_track = Vec::with_capacity(128 + codec_private.len());
        ebml_elem_uint(&mut v_track, 0xD7, 1); // TrackNumber
        ebml_elem_uint(&mut v_track, 0x73C5, 1); // TrackUID
        ebml_elem_uint(&mut v_track, 0x83, 1); // TrackType = video
        ebml_elem_uint(&mut v_track, 0x9C, 0); // FlagLacing = 0
        let codec_id = match codec {
            ActiveVideoCodec::H264 => "V_MPEG4/ISO/AVC",
            ActiveVideoCodec::Hevc => "V_MPEGH/ISO/HEVC",
            ActiveVideoCodec::Tiles => return Err("Cannot mux Tile frames into MKV".into()),
        };
        ebml_elem_str(&mut v_track, 0x86, codec_id);
        ebml_elem_bytes(&mut v_track, 0x63A2, codec_private);
        let mut video_box = Vec::with_capacity(32);
        ebml_elem_uint(&mut video_box, 0xB0, u64::from(width)); // PixelWidth
        ebml_elem_uint(&mut video_box, 0xBA, u64::from(height)); // PixelHeight
        ebml_elem_bytes(&mut v_track, 0xE0, &video_box);
        ebml_elem_bytes(&mut tracks_body, 0xAE, &v_track);

        // Track 2: Optional 48 kHz Stereo Opus Audio
        if include_audio {
            let mut a_track = Vec::with_capacity(128);
            ebml_elem_uint(&mut a_track, 0xD7, 2); // TrackNumber
            ebml_elem_uint(&mut a_track, 0x73C5, 2); // TrackUID
            ebml_elem_uint(&mut a_track, 0x83, 2); // TrackType = audio
            ebml_elem_uint(&mut a_track, 0x9C, 0); // FlagLacing = 0
            ebml_elem_str(&mut a_track, 0x86, "A_OPUS");
            let opus_head = build_opus_head_mkv(AUDIO_SAMPLE_RATE, AUDIO_CHANNELS);
            ebml_elem_bytes(&mut a_track, 0x63A2, &opus_head);
            ebml_elem_uint(&mut a_track, 0x56AA, OPUS_CODEC_DELAY_NS);
            ebml_elem_uint(&mut a_track, 0x56BB, OPUS_SEEK_PREROLL_NS);
            let mut audio_box = Vec::with_capacity(32);
            ebml_elem_f64(&mut audio_box, 0xB5, f64::from(AUDIO_SAMPLE_RATE)); // SamplingFrequency
            ebml_elem_uint(&mut audio_box, 0x9F, u64::from(AUDIO_CHANNELS)); // Channels
            ebml_elem_bytes(&mut a_track, 0xE1, &audio_box);
            ebml_elem_bytes(&mut tracks_body, 0xAE, &a_track);
        }
        ebml_elem_bytes(&mut header, 0x1654AE6B, &tracks_body);

        writer
            .write_all(&header)
            .map_err(|e| format!("Failed writing MKV header: {e}"))?;

        Ok(Self {
            writer,
            bytes_written: header.len() as u64,
            segment_size_pos,
            segment_data_start,
            seekhead_pos,
            info_rel_pos,
            tracks_rel_pos,
            duration_val_pos,
            include_audio,
            open_cluster: None,
            cues: Vec::new(),
            last_pts_ms: 0,
            finished: false,
        })
    }

    fn close_current_cluster(&mut self) -> Result<(), String> {
        let Some(cluster) = self.open_cluster.take() else {
            return Ok(());
        };
        let end_pos = self.bytes_written;
        let data_len = end_pos.saturating_sub(cluster.data_start);
        self.writer
            .flush()
            .map_err(|e| format!("Failed flushing MKV cluster: {e}"))?;
        self.writer
            .seek(SeekFrom::Start(cluster.size_pos))
            .map_err(|e| format!("Failed seeking MKV cluster header: {e}"))?;
        let mut size_buf = Vec::with_capacity(8);
        ebml_write_vint8(&mut size_buf, data_len);
        self.writer
            .write_all(&size_buf)
            .map_err(|e| format!("Failed patching MKV cluster size: {e}"))?;
        self.writer
            .seek(SeekFrom::Start(end_pos))
            .map_err(|e| format!("Failed seeking to end of MKV cluster: {e}"))?;
        Ok(())
    }

    fn open_new_cluster(&mut self, timecode_ms: u64, add_cue: bool) -> Result<(), String> {
        self.close_current_cluster()?;
        let cluster_pos = self.bytes_written;
        let mut buf = Vec::with_capacity(32);
        ebml_write_id(&mut buf, 0x1F43B675); // Cluster
        let size_pos = cluster_pos + buf.len() as u64;
        buf.extend_from_slice(&EBML_UNKNOWN_SIZE_8);
        let data_start = cluster_pos + buf.len() as u64;
        ebml_elem_uint(&mut buf, 0xE7, timecode_ms); // Cluster Timestamp
        self.writer
            .write_all(&buf)
            .map_err(|e| format!("Failed writing MKV cluster header: {e}"))?;
        self.bytes_written = self.bytes_written.saturating_add(buf.len() as u64);
        if add_cue {
            self.cues
                .push((timecode_ms, cluster_pos.saturating_sub(self.segment_data_start)));
        }
        self.open_cluster = Some(OpenMkvCluster {
            size_pos,
            data_start,
            timecode_ms,
            has_video_cue: add_cue,
        });
        Ok(())
    }

    fn write_simple_block(
        &mut self,
        track_num: u8,
        pts_ms: u64,
        is_keyframe: bool,
        payload: &[u8],
    ) -> Result<(), String> {
        let needs_new = match self.open_cluster {
            None => true,
            Some(ref c) => {
                (track_num == 1 && is_keyframe && (pts_ms > c.timecode_ms || !c.has_video_cue))
                    || pts_ms < c.timecode_ms
                    || pts_ms.saturating_sub(c.timecode_ms) > MKV_MAX_CLUSTER_SPAN_MS
            }
        };
        if needs_new {
            self.open_new_cluster(pts_ms, track_num == 1 && is_keyframe)?;
        }
        let cluster_tc = self
            .open_cluster
            .as_ref()
            .map(|c| c.timecode_ms)
            .unwrap_or(pts_ms);
        let rel_tc =
            (pts_ms as i64 - cluster_tc as i64).clamp(i16::MIN as i64, i16::MAX as i64) as i16;

        let block_len = 4u64.saturating_add(payload.len() as u64);
        let mut prefix = Vec::with_capacity(16);
        ebml_write_id(&mut prefix, 0xA3); // SimpleBlock
        ebml_write_vint(&mut prefix, block_len);
        prefix.push(0x80 | track_num); // TrackNumber VINT (1 or 2)
        prefix.extend_from_slice(&rel_tc.to_be_bytes());
        prefix.push(if is_keyframe { 0x80 } else { 0x00 });

        self.writer
            .write_all(&prefix)
            .and_then(|_| self.writer.write_all(payload))
            .map_err(|e| format!("Failed writing MKV SimpleBlock: {e}"))?;
        self.bytes_written = self
            .bytes_written
            .saturating_add(prefix.len() as u64)
            .saturating_add(payload.len() as u64);
        if pts_ms > self.last_pts_ms {
            self.last_pts_ms = pts_ms;
        }
        Ok(())
    }

    pub fn write_video(
        &mut self,
        pts_ms: u64,
        is_keyframe: bool,
        sample_bytes: &[u8],
    ) -> Result<(), String> {
        self.write_simple_block(1, pts_ms, is_keyframe, sample_bytes)
    }

    pub fn write_audio(&mut self, pts_ms: u64, opus_bytes: &[u8]) -> Result<(), String> {
        if !self.include_audio {
            return Ok(());
        }
        self.write_simple_block(2, pts_ms, true, opus_bytes)
    }

    pub fn bytes_written(&self) -> u64 {
        self.bytes_written
    }

    pub fn finish(&mut self) -> Result<u64, String> {
        if self.finished {
            return Ok(self.bytes_written);
        }
        self.finished = true;
        self.close_current_cluster()?;

        // Write Cues (0x1C53BB6B) for instant seeking
        let cues_rel_pos = if !self.cues.is_empty() {
            let rel = self.bytes_written.saturating_sub(self.segment_data_start);
            let mut cues_body = Vec::with_capacity(self.cues.len() * 24);
            for &(cue_time, cluster_rel_pos) in &self.cues {
                let mut pos_body = Vec::with_capacity(16);
                ebml_elem_uint(&mut pos_body, 0xF7, 1); // CueTrack = 1 (Video)
                ebml_elem_uint(&mut pos_body, 0xF1, cluster_rel_pos); // CueClusterPosition
                let mut point_body = Vec::with_capacity(24);
                ebml_elem_uint(&mut point_body, 0xB3, cue_time); // CueTime
                ebml_elem_bytes(&mut point_body, 0xB7, &pos_body); // CueTrackPositions
                ebml_elem_bytes(&mut cues_body, 0xBB, &point_body); // CuePoint
            }
            let mut cues_elem = Vec::with_capacity(cues_body.len() + 16);
            ebml_elem_bytes(&mut cues_elem, 0x1C53BB6B, &cues_body);
            self.writer
                .write_all(&cues_elem)
                .map_err(|e| format!("Failed writing MKV Cues: {e}"))?;
            self.bytes_written = self.bytes_written.saturating_add(cues_elem.len() as u64);
            Some(rel)
        } else {
            None
        };

        let end_pos = self.bytes_written;
        let segment_len = end_pos.saturating_sub(self.segment_data_start);
        let duration_ms =
            (self.last_pts_ms.saturating_add(u64::from(MP4_FINAL_VIDEO_SAMPLE_DURATION_MS))) as f64;

        self.writer
            .flush()
            .map_err(|e| format!("Failed flushing MKV before finalize: {e}"))?;

        // Patch SeekHead into reserved header slot so VLC/WMP/FFmpeg jump straight to Cues
        if let Some(seekhead_bytes) =
            build_mkv_seekhead_slot(self.info_rel_pos, self.tracks_rel_pos, cues_rel_pos)
        {
            self.writer
                .seek(SeekFrom::Start(self.seekhead_pos))
                .map_err(|e| format!("Failed seeking MKV SeekHead: {e}"))?;
            self.writer
                .write_all(&seekhead_bytes)
                .map_err(|e| format!("Failed patching MKV SeekHead: {e}"))?;
        }

        // Patch Duration
        self.writer
            .seek(SeekFrom::Start(self.duration_val_pos))
            .map_err(|e| format!("Failed seeking MKV duration: {e}"))?;
        self.writer
            .write_all(&duration_ms.to_be_bytes())
            .map_err(|e| format!("Failed patching MKV duration: {e}"))?;
        // Patch Segment total size
        self.writer
            .seek(SeekFrom::Start(self.segment_size_pos))
            .map_err(|e| format!("Failed seeking MKV segment size: {e}"))?;
        let mut seg_size_buf = Vec::with_capacity(8);
        ebml_write_vint8(&mut seg_size_buf, segment_len);
        self.writer
            .write_all(&seg_size_buf)
            .map_err(|e| format!("Failed patching MKV segment size: {e}"))?;
        self.writer
            .flush()
            .map_err(|e| format!("Failed finalizing MKV flush: {e}"))?;
        Ok(self.bytes_written)
    }
}

// ==================== Streaming ISO BMFF (MP4) Muxer ====================

fn mp4_box(fourcc: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let total = (8usize + payload.len()) as u32;
    let mut out = Vec::with_capacity(total as usize);
    out.extend_from_slice(&total.to_be_bytes());
    out.extend_from_slice(fourcc);
    out.extend_from_slice(payload);
    out
}

fn mp4_full_box(fourcc: &[u8; 4], version: u8, flags: u32, payload: &[u8]) -> Vec<u8> {
    let mut body = Vec::with_capacity(4 + payload.len());
    body.push(version);
    body.push(((flags >> 16) & 0xFF) as u8);
    body.push(((flags >> 8) & 0xFF) as u8);
    body.push((flags & 0xFF) as u8);
    body.extend_from_slice(payload);
    mp4_box(fourcc, &body)
}

struct Mp4SampleMeta {
    offset: u64,
    size: u32,
    pts_ms: u64,
    is_keyframe: bool,
}

pub struct Mp4Muxer {
    writer: BufWriter<File>,
    codec: ActiveVideoCodec,
    width: u32,
    height: u32,
    codec_config: Vec<u8>,
    bytes_written: u64,
    mdat_start: u64,
    video_samples: Vec<Mp4SampleMeta>,
    audio_samples: Vec<Mp4SampleMeta>,
    silent_opus_frame: Option<Vec<u8>>,
    audio_next_pts_ms: Option<u64>,
    finished: bool,
}

impl Mp4Muxer {
    pub fn start(
        file: File,
        codec: ActiveVideoCodec,
        width: u32,
        height: u32,
        codec_config: Vec<u8>,
        include_audio: bool,
    ) -> Result<Self, String> {
        let mut writer = BufWriter::with_capacity(64 * 1024, file);

        // 1. ftyp box
        let mut ftyp_body = Vec::with_capacity(24);
        ftyp_body.extend_from_slice(b"isom");
        ftyp_body.extend_from_slice(&0x0000_0200u32.to_be_bytes());
        ftyp_body.extend_from_slice(b"isom");
        ftyp_body.extend_from_slice(b"iso2");
        match codec {
            ActiveVideoCodec::H264 => ftyp_body.extend_from_slice(b"avc1"),
            ActiveVideoCodec::Hevc => ftyp_body.extend_from_slice(b"hvc1"),
            ActiveVideoCodec::Tiles => return Err("Cannot mux Tile frames into MP4".into()),
        }
        ftyp_body.extend_from_slice(b"mp41");
        let ftyp = mp4_box(b"ftyp", &ftyp_body);

        // 2. 64-bit extended mdat box header (handles >4 GiB recordings cleanly)
        let mdat_start = ftyp.len() as u64;
        let mut mdat_hdr = [0u8; 16];
        mdat_hdr[0..4].copy_from_slice(&1u32.to_be_bytes()); // size == 1 -> largesize follows
        mdat_hdr[4..8].copy_from_slice(b"mdat");
        mdat_hdr[8..16].copy_from_slice(&16u64.to_be_bytes()); // placeholder patched on finish

        writer
            .write_all(&ftyp)
            .and_then(|_| writer.write_all(&mdat_hdr))
            .map_err(|e| format!("Failed writing MP4 header: {e}"))?;

        let silent_opus_frame = if include_audio {
            NativeAudioEncoder::new().ok().and_then(|mut enc| {
                enc.encode_frame(&[0.0f32; AUDIO_FRAME_INTERLEAVED_SAMPLES])
                    .ok()
            })
        } else {
            None
        };

        Ok(Self {
            writer,
            codec,
            width,
            height,
            codec_config,
            bytes_written: mdat_start + 16,
            mdat_start,
            video_samples: Vec::with_capacity(4096),
            audio_samples: Vec::with_capacity(if include_audio { 4096 } else { 0 }),
            silent_opus_frame,
            audio_next_pts_ms: None,
            finished: false,
        })
    }

    pub fn write_video(
        &mut self,
        pts_ms: u64,
        is_keyframe: bool,
        sample_bytes: &[u8],
    ) -> Result<bool, String> {
        if self.video_samples.len() >= MAX_MP4_SAMPLES_PER_TRACK {
            return Ok(false);
        }
        let sz = u32::try_from(sample_bytes.len())
            .map_err(|_| "Video sample exceeds 4 GiB".to_string())?;
        let offset = self.bytes_written;
        self.writer
            .write_all(sample_bytes)
            .map_err(|e| format!("Failed writing MP4 video sample: {e}"))?;
        self.bytes_written = self.bytes_written.saturating_add(u64::from(sz));
        let mono_pts = self
            .video_samples
            .last()
            .map(|prev| pts_ms.max(prev.pts_ms.saturating_add(1)))
            .unwrap_or(pts_ms);
        self.video_samples.push(Mp4SampleMeta {
            offset,
            size: sz,
            pts_ms: mono_pts,
            is_keyframe,
        });
        Ok(true)
    }

    fn write_raw_audio_sample(&mut self, pts_ms: u64, opus_bytes: &[u8]) -> Result<bool, String> {
        if self.audio_samples.len() >= MAX_MP4_SAMPLES_PER_TRACK {
            return Ok(false);
        }
        let sz = u32::try_from(opus_bytes.len())
            .map_err(|_| "Audio packet exceeds 4 GiB".to_string())?;
        let offset = self.bytes_written;
        self.writer
            .write_all(opus_bytes)
            .map_err(|e| format!("Failed writing MP4 audio sample: {e}"))?;
        self.bytes_written = self.bytes_written.saturating_add(u64::from(sz));
        self.audio_samples.push(Mp4SampleMeta {
            offset,
            size: sz,
            pts_ms,
            is_keyframe: true,
        });
        Ok(true)
    }

    pub fn write_audio(&mut self, pts_ms: u64, opus_bytes: &[u8]) -> Result<bool, String> {
        // Fill full pre-audio lead-in or DTX silence gaps with valid 20 ms silent Opus frames
        // bounded ONLY by remaining track capacity (never splitting one silence gap across
        // resumed real packets), using a 120 ms threshold so routine WAN jitter never triggers fill.
        if let Some(silent) = self.silent_opus_frame.clone() {
            let expected_ms = self.audio_next_pts_ms.unwrap_or(0);
            let needs_fill = if self.audio_next_pts_ms.is_none() {
                pts_ms >= u64::from(AUDIO_FRAME_DURATION_MS)
            } else {
                pts_ms > expected_ms.saturating_add(MP4_DTX_GAP_THRESHOLD_MS)
            };
            if needs_fill {
                let gap_ms = pts_ms - expected_ms;
                let fill_count = (gap_ms / u64::from(AUDIO_FRAME_DURATION_MS)) as usize;
                let remaining_cap = MAX_MP4_SAMPLES_PER_TRACK.saturating_sub(self.audio_samples.len());
                if fill_count.saturating_add(1) > remaining_cap {
                    // Cleanly signal capacity exhaustion so recording auto-finalizes without tearing audio.
                    return Ok(false);
                }
                for step in 0..fill_count {
                    let fill_pts = expected_ms
                        .saturating_add((step as u64) * u64::from(AUDIO_FRAME_DURATION_MS));
                    if !self.write_raw_audio_sample(fill_pts, &silent)? {
                        return Ok(false);
                    }
                }
                self.audio_next_pts_ms = Some(
                    expected_ms
                        .saturating_add((fill_count as u64) * u64::from(AUDIO_FRAME_DURATION_MS)),
                );
            }
        }
        let cur_pts = self.audio_next_pts_ms.unwrap_or(0);
        let ok = self.write_raw_audio_sample(cur_pts, opus_bytes)?;
        if ok {
            self.audio_next_pts_ms = Some(cur_pts.saturating_add(u64::from(AUDIO_FRAME_DURATION_MS)));
        }
        Ok(ok)
    }

    pub fn bytes_written(&self) -> u64 {
        self.bytes_written
    }

    /// Builds the `stts` box for video AND returns the exact sum of all sample deltas so `mdhd`,
    /// `tkhd`, and `mvhd` always agree identically with `stts`.
    fn build_stts_video_and_duration(&self) -> (Vec<u8>, u64) {
        let mut runs: Vec<(u32, u32)> = Vec::new();
        let n = self.video_samples.len();
        let mut total_dur_ms = 0u64;
        for i in 0..n {
            let delta = if i + 1 < n {
                self.video_samples[i + 1]
                    .pts_ms
                    .saturating_sub(self.video_samples[i].pts_ms)
                    .clamp(1, u32::MAX as u64) as u32
            } else {
                MP4_FINAL_VIDEO_SAMPLE_DURATION_MS
            };
            total_dur_ms = total_dur_ms.saturating_add(u64::from(delta));
            if let Some(last) = runs.last_mut()
                && last.1 == delta
            {
                last.0 = last.0.saturating_add(1);
            } else {
                runs.push((1, delta));
            }
        }
        let mut body = Vec::with_capacity(4 + runs.len() * 8);
        body.extend_from_slice(&(runs.len() as u32).to_be_bytes());
        for (cnt, delta) in runs {
            body.extend_from_slice(&cnt.to_be_bytes());
            body.extend_from_slice(&delta.to_be_bytes());
        }
        (mp4_full_box(b"stts", 0, 0, &body), total_dur_ms)
    }

    fn build_stss_video(&self) -> Vec<u8> {
        let syncs: Vec<u32> = self
            .video_samples
            .iter()
            .enumerate()
            .filter_map(|(i, s)| s.is_keyframe.then_some((i + 1) as u32))
            .collect();
        let mut body = Vec::with_capacity(4 + syncs.len() * 4);
        body.extend_from_slice(&(syncs.len() as u32).to_be_bytes());
        for idx in syncs {
            body.extend_from_slice(&idx.to_be_bytes());
        }
        mp4_full_box(b"stss", 0, 0, &body)
    }

    fn build_stsc_single() -> Vec<u8> {
        let mut body = Vec::with_capacity(16);
        body.extend_from_slice(&1u32.to_be_bytes()); // entry_count = 1
        body.extend_from_slice(&1u32.to_be_bytes()); // first_chunk = 1
        body.extend_from_slice(&1u32.to_be_bytes()); // samples_per_chunk = 1
        body.extend_from_slice(&1u32.to_be_bytes()); // sample_description_index = 1
        mp4_full_box(b"stsc", 0, 0, &body)
    }

    fn build_stsz(samples: &[Mp4SampleMeta]) -> Vec<u8> {
        let mut body = Vec::with_capacity(8 + samples.len() * 4);
        body.extend_from_slice(&0u32.to_be_bytes()); // sample_size = 0 (variable)
        body.extend_from_slice(&(samples.len() as u32).to_be_bytes());
        for s in samples {
            body.extend_from_slice(&s.size.to_be_bytes());
        }
        mp4_full_box(b"stsz", 0, 0, &body)
    }

    fn build_co64(samples: &[Mp4SampleMeta]) -> Vec<u8> {
        let mut body = Vec::with_capacity(4 + samples.len() * 8);
        body.extend_from_slice(&(samples.len() as u32).to_be_bytes());
        for s in samples {
            body.extend_from_slice(&s.offset.to_be_bytes());
        }
        mp4_full_box(b"co64", 0, 0, &body)
    }

    fn build_dinf() -> Vec<u8> {
        let url_box = mp4_full_box(b"url ", 0, 1, &[]);
        let mut dref_body = Vec::with_capacity(4 + url_box.len());
        dref_body.extend_from_slice(&1u32.to_be_bytes());
        dref_body.extend_from_slice(&url_box);
        let dref = mp4_full_box(b"dref", 0, 0, &dref_body);
        mp4_box(b"dinf", &dref)
    }

    fn build_tkhd(
        track_id: u32,
        duration_ms: u64,
        width: u32,
        height: u32,
        is_audio: bool,
    ) -> Vec<u8> {
        let mut body = Vec::with_capacity(92);
        body.extend_from_slice(&0u64.to_be_bytes()); // creation_time
        body.extend_from_slice(&0u64.to_be_bytes()); // modification_time
        body.extend_from_slice(&track_id.to_be_bytes());
        body.extend_from_slice(&0u32.to_be_bytes()); // reserved
        body.extend_from_slice(&duration_ms.to_be_bytes());
        body.extend_from_slice(&[0u8; 8]); // reserved
        body.extend_from_slice(&0i16.to_be_bytes()); // layer
        body.extend_from_slice(&(if is_audio { 1i16 } else { 0i16 }).to_be_bytes());
        body.extend_from_slice(&(if is_audio { 0x0100u16 } else { 0u16 }).to_be_bytes());
        body.extend_from_slice(&0u16.to_be_bytes()); // reserved
        for &m in &[0x0001_0000u32, 0, 0, 0, 0x0001_0000, 0, 0, 0, 0x4000_0000] {
            body.extend_from_slice(&m.to_be_bytes());
        }
        body.extend_from_slice(&(width << 16).to_be_bytes());
        body.extend_from_slice(&(height << 16).to_be_bytes());
        mp4_full_box(b"tkhd", 1, 3, &body)
    }

    fn build_mdhd(timescale: u32, duration_ticks: u64) -> Vec<u8> {
        let mut body = Vec::with_capacity(32);
        body.extend_from_slice(&0u64.to_be_bytes()); // creation_time
        body.extend_from_slice(&0u64.to_be_bytes()); // modification_time
        body.extend_from_slice(&timescale.to_be_bytes());
        body.extend_from_slice(&duration_ticks.to_be_bytes());
        body.extend_from_slice(&0x55C4u16.to_be_bytes()); // language = "und"
        body.extend_from_slice(&0u16.to_be_bytes()); // pre_defined
        mp4_full_box(b"mdhd", 1, 0, &body)
    }

    fn build_hdlr(handler_type: &[u8; 4], name: &str) -> Vec<u8> {
        let mut body = Vec::with_capacity(24 + name.len());
        body.extend_from_slice(&0u32.to_be_bytes()); // pre_defined
        body.extend_from_slice(handler_type);
        body.extend_from_slice(&[0u8; 12]); // reserved
        body.extend_from_slice(name.as_bytes());
        body.push(0); // NUL terminator
        mp4_full_box(b"hdlr", 0, 0, &body)
    }

    fn build_video_trak(&self, stts: Vec<u8>, duration_ms: u64) -> Vec<u8> {
        let tkhd = Self::build_tkhd(1, duration_ms, self.width, self.height, false);
        let mdhd = Self::build_mdhd(1000, duration_ms);
        let hdlr = Self::build_hdlr(b"vide", "VersyxDesk Video");
        let vmhd = mp4_full_box(b"vmhd", 0, 1, &[0u8; 8]);
        let dinf = Self::build_dinf();

        let (sample_fourcc, cfg_fourcc) = match self.codec {
            ActiveVideoCodec::Hevc => (b"hvc1", b"hvcC"),
            _ => (b"avc1", b"avcC"),
        };
        let cfg_box = mp4_box(cfg_fourcc, &self.codec_config);
        let mut vse = Vec::with_capacity(78 + cfg_box.len());
        vse.extend_from_slice(&[0u8; 6]);
        vse.extend_from_slice(&1u16.to_be_bytes());
        vse.extend_from_slice(&[0u8; 16]);
        vse.extend_from_slice(&(self.width as u16).to_be_bytes());
        vse.extend_from_slice(&(self.height as u16).to_be_bytes());
        vse.extend_from_slice(&0x0048_0000u32.to_be_bytes());
        vse.extend_from_slice(&0x0048_0000u32.to_be_bytes());
        vse.extend_from_slice(&0u32.to_be_bytes());
        vse.extend_from_slice(&1u16.to_be_bytes());
        vse.extend_from_slice(&[0u8; 32]);
        vse.extend_from_slice(&0x0018u16.to_be_bytes());
        vse.extend_from_slice(&(-1i16).to_be_bytes());
        vse.extend_from_slice(&cfg_box);
        let sample_entry = mp4_box(sample_fourcc, &vse);

        let mut stsd_body = Vec::with_capacity(4 + sample_entry.len());
        stsd_body.extend_from_slice(&1u32.to_be_bytes());
        stsd_body.extend_from_slice(&sample_entry);
        let stsd = mp4_full_box(b"stsd", 0, 0, &stsd_body);

        let mut stbl_body = Vec::new();
        stbl_body.extend_from_slice(&stsd);
        stbl_body.extend_from_slice(&stts);
        stbl_body.extend_from_slice(&self.build_stss_video());
        stbl_body.extend_from_slice(&Self::build_stsc_single());
        stbl_body.extend_from_slice(&Self::build_stsz(&self.video_samples));
        stbl_body.extend_from_slice(&Self::build_co64(&self.video_samples));
        let stbl = mp4_box(b"stbl", &stbl_body);

        let mut minf_body = Vec::new();
        minf_body.extend_from_slice(&vmhd);
        minf_body.extend_from_slice(&dinf);
        minf_body.extend_from_slice(&stbl);
        let minf = mp4_box(b"minf", &minf_body);

        let mut mdia_body = Vec::new();
        mdia_body.extend_from_slice(&mdhd);
        mdia_body.extend_from_slice(&hdlr);
        mdia_body.extend_from_slice(&minf);
        let mdia = mp4_box(b"mdia", &mdia_body);

        let mut trak_body = Vec::with_capacity(tkhd.len() + mdia.len());
        trak_body.extend_from_slice(&tkhd);
        trak_body.extend_from_slice(&mdia);
        mp4_box(b"trak", &trak_body)
    }

    fn build_audio_trak(&self) -> (Vec<u8>, u64) {
        let total_ticks =
            (self.audio_samples.len() as u64).saturating_mul(AUDIO_FRAME_SAMPLES_PER_CHANNEL as u64);
        let playable_ticks = total_ticks.saturating_sub(u64::from(OPUS_PRE_SKIP_SAMPLES));
        let audio_duration_ms = playable_ticks
            .saturating_mul(1000)
            .checked_div(u64::from(AUDIO_SAMPLE_RATE))
            .unwrap_or(0);

        let tkhd = Self::build_tkhd(2, audio_duration_ms, 0, 0, true);

        // ISO BMFF Opus edit list (`edts`/`elst`) trimming the 312-sample pre-skip cleanly
        let mut elst_body = Vec::with_capacity(24);
        elst_body.extend_from_slice(&1u32.to_be_bytes()); // entry_count = 1
        elst_body.extend_from_slice(&audio_duration_ms.to_be_bytes()); // segment_duration (movie timescale 1000)
        elst_body.extend_from_slice(&i64::from(OPUS_PRE_SKIP_SAMPLES).to_be_bytes()); // media_time (48 kHz ticks)
        elst_body.extend_from_slice(&1i16.to_be_bytes()); // media_rate_integer
        elst_body.extend_from_slice(&0i16.to_be_bytes()); // media_rate_fraction
        let elst = mp4_full_box(b"elst", 1, 0, &elst_body);
        let edts = mp4_box(b"edts", &elst);

        let mdhd = Self::build_mdhd(AUDIO_SAMPLE_RATE, total_ticks);
        let hdlr = Self::build_hdlr(b"soun", "VersyxDesk Audio");
        let smhd = mp4_full_box(b"smhd", 0, 0, &[0u8; 4]);
        let dinf = Self::build_dinf();

        let dops = mp4_box(b"dOps", &build_opus_dops_mp4(AUDIO_SAMPLE_RATE, AUDIO_CHANNELS));
        let mut ase = Vec::with_capacity(28 + dops.len());
        ase.extend_from_slice(&[0u8; 6]);
        ase.extend_from_slice(&1u16.to_be_bytes());
        ase.extend_from_slice(&[0u8; 8]);
        ase.extend_from_slice(&u16::from(AUDIO_CHANNELS).to_be_bytes());
        ase.extend_from_slice(&16u16.to_be_bytes());
        ase.extend_from_slice(&0u16.to_be_bytes());
        ase.extend_from_slice(&0u16.to_be_bytes());
        ase.extend_from_slice(&(AUDIO_SAMPLE_RATE << 16).to_be_bytes());
        ase.extend_from_slice(&dops);
        let sample_entry = mp4_box(b"Opus", &ase);

        let mut stsd_body = Vec::with_capacity(4 + sample_entry.len());
        stsd_body.extend_from_slice(&1u32.to_be_bytes());
        stsd_body.extend_from_slice(&sample_entry);
        let stsd = mp4_full_box(b"stsd", 0, 0, &stsd_body);

        let mut stts_body = Vec::with_capacity(12);
        stts_body.extend_from_slice(&1u32.to_be_bytes());
        stts_body.extend_from_slice(&(self.audio_samples.len() as u32).to_be_bytes());
        stts_body.extend_from_slice(&(AUDIO_FRAME_SAMPLES_PER_CHANNEL as u32).to_be_bytes());
        let stts = mp4_full_box(b"stts", 0, 0, &stts_body);

        // ISO BMFF Opus seek pre-roll (`sgpd` + `sbgp` grouping_type = 'roll', roll_distance = -4 = 80 ms)
        let mut sgpd_body = Vec::with_capacity(14);
        sgpd_body.extend_from_slice(b"roll");
        sgpd_body.extend_from_slice(&2u32.to_be_bytes()); // default_length = 2
        sgpd_body.extend_from_slice(&1u32.to_be_bytes()); // entry_count = 1
        sgpd_body.extend_from_slice(&(-4i16).to_be_bytes()); // roll_distance = -4 frames (80 ms)
        let sgpd = mp4_full_box(b"sgpd", 1, 0, &sgpd_body);

        let mut sbgp_body = Vec::with_capacity(16);
        sbgp_body.extend_from_slice(b"roll");
        sbgp_body.extend_from_slice(&1u32.to_be_bytes()); // entry_count = 1
        sbgp_body.extend_from_slice(&(self.audio_samples.len() as u32).to_be_bytes());
        sbgp_body.extend_from_slice(&1u32.to_be_bytes()); // group_description_index = 1
        let sbgp = mp4_full_box(b"sbgp", 0, 0, &sbgp_body);

        let mut stbl_body = Vec::new();
        stbl_body.extend_from_slice(&stsd);
        stbl_body.extend_from_slice(&stts);
        stbl_body.extend_from_slice(&Self::build_stsc_single());
        stbl_body.extend_from_slice(&Self::build_stsz(&self.audio_samples));
        stbl_body.extend_from_slice(&Self::build_co64(&self.audio_samples));
        stbl_body.extend_from_slice(&sgpd);
        stbl_body.extend_from_slice(&sbgp);
        let stbl = mp4_box(b"stbl", &stbl_body);

        let mut minf_body = Vec::new();
        minf_body.extend_from_slice(&smhd);
        minf_body.extend_from_slice(&dinf);
        minf_body.extend_from_slice(&stbl);
        let minf = mp4_box(b"minf", &minf_body);

        let mut mdia_body = Vec::new();
        mdia_body.extend_from_slice(&mdhd);
        mdia_body.extend_from_slice(&hdlr);
        mdia_body.extend_from_slice(&minf);
        let mdia = mp4_box(b"mdia", &mdia_body);

        let mut trak_body = Vec::with_capacity(tkhd.len() + edts.len() + mdia.len());
        trak_body.extend_from_slice(&tkhd);
        trak_body.extend_from_slice(&edts);
        trak_body.extend_from_slice(&mdia);
        (mp4_box(b"trak", &trak_body), audio_duration_ms)
    }

    pub fn finish(&mut self) -> Result<u64, String> {
        if self.finished {
            return Ok(self.bytes_written);
        }
        self.finished = true;

        let end_of_mdat = self.bytes_written;
        let mdat_size = end_of_mdat.saturating_sub(self.mdat_start);

        self.writer
            .flush()
            .map_err(|e| format!("Failed flushing MP4 mdat: {e}"))?;
        // Patch 64-bit mdat largesize
        self.writer
            .seek(SeekFrom::Start(self.mdat_start + 8))
            .map_err(|e| format!("Failed seeking MP4 mdat size: {e}"))?;
        self.writer
            .write_all(&mdat_size.to_be_bytes())
            .map_err(|e| format!("Failed patching MP4 mdat size: {e}"))?;
        self.writer
            .seek(SeekFrom::Start(end_of_mdat))
            .map_err(|e| format!("Failed seeking to end of MP4 mdat: {e}"))?;

        let (stts_video, video_dur_ms) = self.build_stts_video_and_duration();
        let has_audio = !self.audio_samples.is_empty();
        let audio_trak_and_dur = has_audio.then(|| self.build_audio_trak());
        let audio_dur_ms = audio_trak_and_dur.as_ref().map_or(0, |(_, d)| *d);
        let movie_dur_ms = video_dur_ms.max(audio_dur_ms);

        // mvhd (version 1, timescale = 1000 ms)
        let mut mvhd_body = Vec::with_capacity(108);
        mvhd_body.extend_from_slice(&0u64.to_be_bytes());
        mvhd_body.extend_from_slice(&0u64.to_be_bytes());
        mvhd_body.extend_from_slice(&1000u32.to_be_bytes());
        mvhd_body.extend_from_slice(&movie_dur_ms.to_be_bytes());
        mvhd_body.extend_from_slice(&0x0001_0000u32.to_be_bytes());
        mvhd_body.extend_from_slice(&0x0100u16.to_be_bytes());
        mvhd_body.extend_from_slice(&[0u8; 10]);
        for &m in &[0x0001_0000u32, 0, 0, 0, 0x0001_0000, 0, 0, 0, 0x4000_0000] {
            mvhd_body.extend_from_slice(&m.to_be_bytes());
        }
        mvhd_body.extend_from_slice(&[0u8; 24]);
        mvhd_body.extend_from_slice(&(if has_audio { 3u32 } else { 2u32 }).to_be_bytes());
        let mvhd = mp4_full_box(b"mvhd", 1, 0, &mvhd_body);

        let v_trak = self.build_video_trak(stts_video, video_dur_ms);
        let mut moov_body = Vec::with_capacity(mvhd.len() + v_trak.len() + 2048);
        moov_body.extend_from_slice(&mvhd);
        moov_body.extend_from_slice(&v_trak);
        if let Some((a_trak, _)) = audio_trak_and_dur {
            moov_body.extend_from_slice(&a_trak);
        }
        let moov = mp4_box(b"moov", &moov_body);

        self.writer
            .write_all(&moov)
            .and_then(|_| self.writer.flush())
            .map_err(|e| format!("Failed writing MP4 moov box: {e}"))?;
        self.bytes_written = self.bytes_written.saturating_add(moov.len() as u64);
        Ok(self.bytes_written)
    }
}

enum ActiveMuxer {
    Mp4(Mp4Muxer),
    Mkv(MkvMuxer),
}

impl ActiveMuxer {
    fn write_video(
        &mut self,
        pts_ms: u64,
        is_keyframe: bool,
        sample_bytes: &[u8],
    ) -> Result<bool, String> {
        match self {
            Self::Mp4(m) => m.write_video(pts_ms, is_keyframe, sample_bytes),
            Self::Mkv(m) => m
                .write_video(pts_ms, is_keyframe, sample_bytes)
                .map(|()| true),
        }
    }

    fn write_audio(&mut self, pts_ms: u64, opus_bytes: &[u8]) -> Result<bool, String> {
        match self {
            Self::Mp4(m) => m.write_audio(pts_ms, opus_bytes),
            Self::Mkv(m) => m.write_audio(pts_ms, opus_bytes).map(|()| true),
        }
    }

    fn bytes_written(&self) -> u64 {
        match self {
            Self::Mp4(m) => m.bytes_written(),
            Self::Mkv(m) => m.bytes_written(),
        }
    }

    fn finish(&mut self) -> Result<u64, String> {
        match self {
            Self::Mp4(m) => m.finish(),
            Self::Mkv(m) => m.finish(),
        }
    }
}

// ==================== Output Path Resolution & Hygiene ====================

/// Resolves the default recordings directory (`%USERPROFILE%\Videos\VersyxDesk`, falling back to
/// `Downloads\VersyxDesk` or `<data_dir>\recordings`) without following symlinks/NTFS junctions.
pub fn resolve_default_recordings_dir() -> PathBuf {
    if let Some(videos) = dirs::video_dir() {
        return videos.join("VersyxDesk");
    }
    if let Some(downloads) = dirs::download_dir() {
        return downloads.join("VersyxDesk");
    }
    resolve_data_dir().join("recordings")
}

fn sanitize_host_slug(host_name: &str) -> String {
    let mut slug = String::with_capacity(32);
    let mut prev_dash = false;
    for ch in host_name.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !slug.is_empty() && !prev_dash {
            slug.push('-');
            prev_dash = true;
        }
        if slug.len() >= 28 {
            break;
        }
    }
    let trimmed = slug.trim_matches('-');
    if trimmed.is_empty() {
        "session".to_string()
    } else {
        trimmed.to_string()
    }
}

#[cfg(target_os = "windows")]
fn mark_handle_delete_on_close(file: &File) -> bool {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::{
        FILE_DISPOSITION_INFO, FileDispositionInfo, SetFileInformationByHandle,
    };

    let raw_handle = HANDLE(file.as_raw_handle());
    let info = FILE_DISPOSITION_INFO { DeleteFile: true };
    unsafe {
        SetFileInformationByHandle(
            raw_handle,
            FileDispositionInfo,
            &info as *const FILE_DISPOSITION_INFO as *const core::ffi::c_void,
            core::mem::size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
        .is_ok()
    }
}

/// Atomically reserves a collision-safe output recording file inside `dir`, unconditionally
/// validating every existing directory component against symlinks/NTFS junctions *before*
/// `create_dir_all` and validating the opened file handle via `validate_opened_regular_file_in_dir`.
pub fn create_recording_file_in_dir(
    dir: &Path,
    host_name: &str,
    format: SessionRecordingFormat,
) -> Result<(PathBuf, File), String> {
    // Always validate all existing ancestors BEFORE creating missing subdirectories.
    validate_dir_chain_no_disallowed_reparse(dir)?;
    if !dir.exists() {
        fs::create_dir_all(dir)
            .map_err(|e| format!("Failed creating recordings directory {}: {e}", dir.display()))?;
    }
    validate_dir_chain_no_disallowed_reparse(dir)?;
    let canon_dir = fs::canonicalize(dir)
        .map_err(|e| format!("Failed canonicalizing recordings directory {}: {e}", dir.display()))?;

    let slug = sanitize_host_slug(host_name);
    let stamp = Utc::now().format("%Y%m%d-%H%M%S");
    let ext = format.extension();

    for attempt in 0..100u32 {
        let name = if attempt == 0 {
            format!("versyxdesk-{slug}-{stamp}.{ext}")
        } else {
            format!("versyxdesk-{slug}-{stamp}-{attempt}.{ext}")
        };
        let candidate = dir.join(name);
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::fs::OpenOptionsExt;
            const GENERIC_WRITE: u32 = 0x4000_0000;
            const DELETE: u32 = 0x0001_0000;
            opts.access_mode(GENERIC_WRITE | DELETE);
        }
        match opts.open(&candidate) {
            Ok(file) => {
                if let Err(err) = validate_opened_regular_file_in_dir(&file, &canon_dir) {
                    #[cfg(target_os = "windows")]
                    let unlinked_by_handle = mark_handle_delete_on_close(&file);
                    #[cfg(not(target_os = "windows"))]
                    let unlinked_by_handle = false;
                    drop(file);
                    if !unlinked_by_handle {
                        let _ = fs::remove_file(&candidate);
                    }
                    return Err(err);
                }
                return Ok((candidate, file));
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => {
                return Err(format!(
                    "Failed creating recording file {}: {err}",
                    candidate.display()
                ));
            }
        }
    }
    Err("Unable to allocate a unique recording filename after 100 attempts.".into())
}

// ==================== Dedicated Background Session Recorder ====================

pub type RecordingStatusCallback = Arc<dyn Fn(SessionRecordingStatus) + Send + Sync>;

pub struct ActiveSessionRecorder {
    tap: RecordingTapSlot,
    tap_gen: u64,
    status: Arc<Mutex<SessionRecordingStatus>>,
    stop_notice: Arc<Mutex<Option<String>>>,
    dropped_packets: Arc<AtomicU64>,
    worker: Option<JoinHandle<()>>,
}

impl ActiveSessionRecorder {
    /// Spawns a dedicated background muxer thread (`"versyxdesk-rec-mux"`) wired into `tap`.
    /// Calls `on_status` with the initial status *before* attaching the tap so downstream caches
    /// can never observe a stale `awaiting_keyframe: true` overwrite after frame #1 arrives.
    pub fn start(
        tap: RecordingTapSlot,
        output_dir: &Path,
        host_name: &str,
        options: SessionRecordingOptions,
        initial_notice: Option<String>,
        on_status: RecordingStatusCallback,
    ) -> Result<(Self, SessionRecordingStatus), String> {
        let (file_path, file) =
            create_recording_file_in_dir(output_dir, host_name, options.format)?;
        let file_path_str = file_path.to_string_lossy().to_string();
        let started_at_ms = Utc::now().timestamp_millis();

        let initial_status = SessionRecordingStatus {
            recording: true,
            awaiting_keyframe: true,
            format: options.format,
            include_audio: options.include_audio,
            codec: None,
            width: 0,
            height: 0,
            started_at_ms: Some(started_at_ms),
            duration_ms: 0,
            video_frames: 0,
            audio_frames: 0,
            bytes_written: 0,
            dropped_packets: 0,
            file_path: Some(file_path_str),
            last_completed_path: None,
            notice: initial_notice,
            last_error: None,
        };

        let status = Arc::new(Mutex::new(initial_status.clone()));
        let stop_notice: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let dropped_packets = Arc::new(AtomicU64::new(0));
        let (tx, rx) = mpsc::sync_channel::<RecordedMediaPacket>(RECORDING_CHANNEL_CAPACITY);

        // Publish initial status BEFORE attaching tap so frame #1 can never race backwards.
        on_status(initial_status.clone());

        let tap_gen = tap.attach(tx, options.include_audio, dropped_packets.clone());

        let status_bg = status.clone();
        let stop_notice_bg = stop_notice.clone();
        let dropped_bg = dropped_packets.clone();
        let tap_bg = tap.clone();
        let path_for_err = file_path.clone();
        let on_status_err = on_status.clone();
        let status_for_err = initial_status.clone();

        let worker = std::thread::Builder::new()
            .name("versyxdesk-rec-mux".into())
            .spawn(move || {
                run_muxer_loop(
                    file,
                    file_path,
                    options,
                    rx,
                    tap_bg,
                    tap_gen,
                    status_bg,
                    stop_notice_bg,
                    dropped_bg,
                    on_status,
                );
            })
            .map_err(|e| {
                tap.detach_if_gen(tap_gen);
                let _ = fs::remove_file(&path_for_err);
                let err_msg = format!("Failed spawning session recorder thread: {e}");
                let mut failed = status_for_err;
                failed.recording = false;
                failed.awaiting_keyframe = false;
                failed.file_path = None;
                failed.notice = None;
                failed.last_error = Some(err_msg.clone());
                on_status_err(failed);
                err_msg
            })?;

        Ok((
            Self {
                tap,
                tap_gen,
                status,
                stop_notice,
                dropped_packets,
                worker: Some(worker),
            },
            initial_status,
        ))
    }

    pub fn snapshot(&self) -> SessionRecordingStatus {
        let mut st = self
            .status
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        st.dropped_packets = self.dropped_packets.load(Ordering::Relaxed);
        st
    }

    /// Detaches this recorder's tap (allowing all already-buffered packets in the channel to
    /// drain cleanly) and joins the muxer thread to finalize the container on disk.
    pub fn stop_and_finalize(mut self) -> SessionRecordingStatus {
        self.tap.detach_if_gen(self.tap_gen);
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
        self.snapshot()
    }

    /// Non-blocking stop signal: detaches this recorder's tap so the worker drains remaining
    /// buffered packets and finalizes cleanly.
    pub fn signal_stop(&self) {
        self.tap.detach_if_gen(self.tap_gen);
    }

    /// Forces a clean stop notice (e.g., mid-stream fallback to `Tiles` mode), overriding any
    /// transient startup notice.
    pub fn signal_stop_with_notice(&self, notice: String) {
        if let Ok(mut sn) = self.stop_notice.lock() {
            *sn = Some(notice.clone());
        }
        if let Ok(mut g) = self.status.lock() {
            g.notice = Some(notice);
        }
        self.tap.detach_if_gen(self.tap_gen);
    }
}

impl Drop for ActiveSessionRecorder {
    fn drop(&mut self) {
        self.tap.detach_if_gen(self.tap_gen);
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

struct LockedStreamFormat {
    monitor_index: u32,
    codec: ActiveVideoCodec,
    width: u32,
    height: u32,
    codec_config: Vec<u8>,
}

#[allow(clippy::too_many_arguments)]
fn run_muxer_loop(
    file: File,
    file_path: PathBuf,
    options: SessionRecordingOptions,
    rx: mpsc::Receiver<RecordedMediaPacket>,
    tap: RecordingTapSlot,
    tap_gen: u64,
    status: Arc<Mutex<SessionRecordingStatus>>,
    stop_notice: Arc<Mutex<Option<String>>>,
    dropped_packets: Arc<AtomicU64>,
    on_status: RecordingStatusCallback,
) {
    let mut file_opt = Some(file);
    let mut muxer: Option<ActiveMuxer> = None;
    let mut locked_format: Option<LockedStreamFormat> = None;
    let mut pre_mux_format: Option<(u32, ActiveVideoCodec, u32, u32)> = None;
    let mut base_instant: Option<Instant> = None;
    let mut cached_vps: Vec<Vec<u8>> = Vec::new();
    let mut cached_sps: Vec<Vec<u8>> = Vec::new();
    let mut cached_pps: Vec<Vec<u8>> = Vec::new();
    let mut video_frames: u64 = 0;
    let mut audio_frames: u64 = 0;
    let mut last_duration_ms: u64 = 0;
    let mut final_notice: Option<String> = None;
    let mut final_error: Option<String> = None;
    let mut last_emit = Instant::now();
    let mut notified_first_frame = false;

    loop {
        let pkt = match rx.recv_timeout(Duration::from_millis(250)) {
            Ok(p) => p,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                // Keep live elapsed clock ticking smoothly even on completely static silent desktops.
                if let Some(base) = base_instant {
                    let wall_ms = base.elapsed().as_millis() as u64;
                    let bytes = muxer.as_ref().map_or(0, ActiveMuxer::bytes_written);
                    let snap = {
                        let mut g = status.lock().unwrap_or_else(|e| e.into_inner());
                        g.duration_ms = last_duration_ms.max(wall_ms);
                        g.bytes_written = bytes;
                        g.dropped_packets = dropped_packets.load(Ordering::Relaxed);
                        g.clone()
                    };
                    on_status(snap);
                    last_emit = Instant::now();
                }
                continue;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        };

        match pkt {
            RecordedMediaPacket::Video {
                monitor_index,
                codec,
                width,
                height,
                is_keyframe,
                arrived_at,
                data,
            } => {
                if !matches!(codec, ActiveVideoCodec::H264 | ActiveVideoCodec::Hevc)
                    || width == 0
                    || height == 0
                    || width > MAX_NATIVE_FB_WIDTH
                    || height > MAX_NATIVE_FB_HEIGHT
                {
                    continue;
                }
                if muxer.is_none() {
                    let cur_fmt = (monitor_index, codec, width, height);
                    if pre_mux_format != Some(cur_fmt) {
                        pre_mux_format = Some(cur_fmt);
                        cached_vps.clear();
                        cached_sps.clear();
                        cached_pps.clear();
                    }
                }
                let au = parse_video_access_unit(codec, &data, is_keyframe);
                let has_param_sets = !au.vps.is_empty() || !au.sps.is_empty() || !au.pps.is_empty();
                if !au.vps.is_empty() {
                    cached_vps = au.vps;
                }
                if !au.sps.is_empty() {
                    cached_sps = au.sps;
                }
                if !au.pps.is_empty() {
                    cached_pps = au.pps;
                }

                // Enforce format & out-of-band parameter-set immutability BEFORE skipping
                // standalone parameter-set-only packets (`au.sample_bytes.is_empty()`).
                if let Some(ref locked) = locked_format {
                    if locked.monitor_index != monitor_index {
                        final_notice = Some(format!(
                            "Recording finalized cleanly: active display switched from monitor #{} to monitor #{}.",
                            locked.monitor_index + 1,
                            monitor_index + 1
                        ));
                        break;
                    }
                    if locked.codec != codec || locked.width != width || locked.height != height {
                        final_notice = Some(format!(
                            "Recording finalized cleanly: remote stream changed from {} {}×{} to {} {}×{}.",
                            locked.codec.badge_label(false),
                            locked.width,
                            locked.height,
                            codec.badge_label(false),
                            width,
                            height
                        ));
                        break;
                    }
                    if has_param_sets {
                        let next_cfg = match codec {
                            ActiveVideoCodec::H264 => build_avcc(&cached_sps, &cached_pps).ok(),
                            ActiveVideoCodec::Hevc => {
                                build_hvcc(&cached_vps, &cached_sps, &cached_pps).ok()
                            }
                            ActiveVideoCodec::Tiles => None,
                        };
                        if let Some(cfg) = next_cfg
                            && cfg != locked.codec_config
                        {
                            final_notice = Some(
                                "Recording finalized cleanly: remote video encoder parameters changed."
                                    .into(),
                            );
                            break;
                        }
                    }
                }

                if au.sample_bytes.is_empty() {
                    continue;
                }

                // Initialize container lazily on the first keyframe that carries full parameter sets.
                if muxer.is_none() {
                    if !au.is_keyframe {
                        continue;
                    }
                    let cfg_res = match codec {
                        ActiveVideoCodec::H264 => build_avcc(&cached_sps, &cached_pps),
                        ActiveVideoCodec::Hevc => build_hvcc(&cached_vps, &cached_sps, &cached_pps),
                        ActiveVideoCodec::Tiles => continue,
                    };
                    let codec_cfg = match cfg_res {
                        Ok(c) => c,
                        Err(_) => continue, // wait for IDR accompanied by full SPS/PPS(/VPS)
                    };
                    let Some(f) = file_opt.take() else {
                        break;
                    };
                    let started = match options.format {
                        SessionRecordingFormat::Mp4 => Mp4Muxer::start(
                            f,
                            codec,
                            width,
                            height,
                            codec_cfg.clone(),
                            options.include_audio,
                        )
                        .map(ActiveMuxer::Mp4),
                        SessionRecordingFormat::Mkv => MkvMuxer::start(
                            f,
                            codec,
                            width,
                            height,
                            &codec_cfg,
                            options.include_audio,
                        )
                        .map(ActiveMuxer::Mkv),
                    };
                    match started {
                        Ok(m) => {
                            muxer = Some(m);
                            locked_format = Some(LockedStreamFormat {
                                monitor_index,
                                codec,
                                width,
                                height,
                                codec_config: codec_cfg,
                            });
                            base_instant = Some(arrived_at);
                        }
                        Err(err) => {
                            final_error = Some(err);
                            break;
                        }
                    }
                }

                let pts_ms = base_instant
                    .map(|b| arrived_at.saturating_duration_since(b).as_millis() as u64)
                    .unwrap_or(0);
                if let Some(ref mut m) = muxer {
                    match m.write_video(pts_ms, au.is_keyframe, &au.sample_bytes) {
                        Ok(true) => {
                            video_frames = video_frames.saturating_add(1);
                            last_duration_ms = last_duration_ms.max(pts_ms);
                        }
                        Ok(false) => {
                            final_notice = Some(
                                "Recording finalized cleanly: maximum MP4 sample index reached."
                                    .into(),
                            );
                            break;
                        }
                        Err(err) => {
                            final_error = Some(err);
                            break;
                        }
                    }
                }
            }
            RecordedMediaPacket::Audio {
                sample_rate,
                channels,
                arrived_at,
                data,
            } => {
                if !options.include_audio
                    || sample_rate != AUDIO_SAMPLE_RATE
                    || channels != AUDIO_CHANNELS
                    || data.is_empty()
                {
                    continue;
                }
                let Some(ref mut m) = muxer else {
                    continue;
                };
                let pts_ms = base_instant
                    .map(|b| arrived_at.saturating_duration_since(b).as_millis() as u64)
                    .unwrap_or(0);
                match m.write_audio(pts_ms, &data) {
                    Ok(true) => {
                        audio_frames = audio_frames.saturating_add(1);
                        last_duration_ms = last_duration_ms.max(pts_ms);
                    }
                    Ok(false) => {
                        final_notice = Some(
                            "Recording finalized cleanly: maximum MP4 audio sample index reached."
                                .into(),
                        );
                        break;
                    }
                    Err(err) => {
                        final_error = Some(err);
                        break;
                    }
                }
            }
        }

        // Emit periodic live telemetry (~4 Hz, plus immediately once on first written keyframe).
        let is_first_frame = video_frames >= 1 && !notified_first_frame;
        if is_first_frame || last_emit.elapsed().as_millis() >= 250 {
            if is_first_frame {
                notified_first_frame = true;
            }
            last_emit = Instant::now();
            let bytes = muxer.as_ref().map_or(0, ActiveMuxer::bytes_written);
            let snap = {
                let mut g = status.lock().unwrap_or_else(|e| e.into_inner());
                g.awaiting_keyframe = muxer.is_none();
                if is_first_frame
                    && stop_notice
                        .lock()
                        .ok()
                        .and_then(|s| s.clone())
                        .is_none()
                {
                    // Clear transient startup notice (e.g. "Switched stream to Auto...") once
                    // live video frames are flowing so it never lingers as a stop/disconnect notice.
                    g.notice = None;
                }
                if let Some(ref locked) = locked_format {
                    g.codec = Some(locked.codec);
                    g.width = locked.width;
                    g.height = locked.height;
                }
                g.duration_ms = last_duration_ms;
                g.video_frames = video_frames;
                g.audio_frames = audio_frames;
                g.bytes_written = bytes;
                g.dropped_packets = dropped_packets.load(Ordering::Relaxed);
                g.clone()
            };
            on_status(snap);
        }
    }

    // Always detach ONLY our own generation on exit (including auto-stop / format change / disk error).
    tap.detach_if_gen(tap_gen);

    let mut total_bytes = muxer.as_ref().map_or(0, ActiveMuxer::bytes_written);
    let mut completed_path: Option<String> = None;

    if video_frames > 0 {
        if let Some(mut m) = muxer {
            match m.finish() {
                Ok(final_bytes) => {
                    total_bytes = final_bytes;
                    completed_path = Some(file_path.to_string_lossy().to_string());
                }
                Err(err) => {
                    if final_error.is_none() {
                        final_error = Some(err);
                    }
                }
            }
            drop(m);
        }
    } else {
        // Zero video frames were written (stopped before IDR OR frame-1 write failed):
        // close file handle before deleting so Windows never leaves a 0-frame corrupt artifact.
        drop(muxer);
        drop(file_opt);
        let _ = fs::remove_file(&file_path);
        total_bytes = 0;
        let explicit_stop_note = stop_notice.lock().ok().and_then(|s| s.clone());
        if final_error.is_none() && final_notice.is_none() && explicit_stop_note.is_none() {
            final_notice = Some(
                "Recording stopped before an H.264/HEVC keyframe arrived (no file saved).".into(),
            );
        }
    }

    let explicit_stop_notice = stop_notice.lock().ok().and_then(|s| s.clone());
    let resolved_notice = final_notice.or(explicit_stop_notice);

    let final_snap = {
        let mut g = status.lock().unwrap_or_else(|e| e.into_inner());
        g.recording = false;
        g.awaiting_keyframe = false;
        if let Some(ref locked) = locked_format {
            g.codec = Some(locked.codec);
            g.width = locked.width;
            g.height = locked.height;
        }
        g.duration_ms = last_duration_ms;
        g.video_frames = video_frames;
        g.audio_frames = audio_frames;
        g.bytes_written = total_bytes;
        g.dropped_packets = dropped_packets.load(Ordering::Relaxed);
        g.file_path = None;
        if let Some(path) = completed_path {
            g.last_completed_path = Some(path);
        }
        g.notice = resolved_notice;
        if let Some(err) = final_error {
            g.last_error = Some(err);
        }
        g.clone()
    };
    on_status(final_snap);
}
