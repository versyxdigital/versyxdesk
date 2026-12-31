//! Pure-Rust Annex-B H.264 (AVC) and H.265 (HEVC) NAL unit parser and AVCC / HVCC / Android
//! MediaCodec CSD converter shared across iOS (`VideoToolbox`) and Android (`MediaCodec`).
//!
//! Eliminates error-prone per-platform Annex-B start-code parsing while enforcing strict frame
//! size (`16 MiB`) and NAL unit count (`4096`) limits.

use crate::error::MobileError;
use crate::types::MobileActiveVideoCodec;

/// Hard upper bound on a single incoming Annex-B access unit (`16 MiB`).
pub const MAX_ANNEX_B_ACCESS_UNIT_BYTES: usize = 16 * 1024 * 1024;
/// Hard upper bound on NAL units parsed from a single access unit (`4096`).
pub const MAX_ANNEX_B_NAL_UNITS: usize = 4096;

const ANNEX_B_START_CODE_4: [u8; 4] = [0x00, 0x00, 0x00, 0x01];

/// Parsed Annex-B H.264 / HEVC access unit prepared for both Apple VideoToolbox (raw parameter
/// sets + 4-byte big-endian length-prefixed `avcc_sample_data`) and Android MediaCodec
/// (4-byte Annex-B `csd0` / `csd1`).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MobileParsedAccessUnit {
    pub codec: MobileActiveVideoCodec,
    /// Raw HEVC VPS NAL units without start codes (always empty for H.264).
    pub vps: Vec<Vec<u8>>,
    /// Raw H.264 / HEVC SPS NAL units without start codes.
    pub sps: Vec<Vec<u8>>,
    /// Raw H.264 / HEVC PPS NAL units without start codes.
    pub pps: Vec<Vec<u8>>,
    /// Android `MediaCodec` `csd-0` buffer:
    /// - H.264: `00 00 00 01 || SPS...` (empty if no SPS present)
    /// - HEVC: `00 00 00 01 || VPS... || 00 00 00 01 || SPS... || 00 00 00 01 || PPS...`
    ///   (non-empty only when VPS, SPS, and PPS are all present)
    pub csd0: Vec<u8>,
    /// Android `MediaCodec` `csd-1` buffer:
    /// - H.264: `00 00 00 01 || PPS...` (empty if no PPS present)
    /// - HEVC: always empty (HEVC puts VPS+SPS+PPS in `csd-0`)
    pub csd1: Vec<u8>,
    /// 4-byte big-endian length-prefixed VCL and SEI NAL units (parameter sets and Access Unit
    /// Delimiters stripped), ready directly for iOS VideoToolbox `CMBlockBufferCreateWithMemoryBlock`.
    pub avcc_sample_data: Vec<u8>,
    /// `true` when the access unit contains an H.264 IDR slice (type 5) or HEVC IRAP random
    /// access slice (BLA/IDR/CRA, types 16..=21).
    pub is_idr: bool,
    /// `true` when the access unit carries a complete decoder parameter set bundle:
    /// - H.264: at least one SPS and one PPS
    /// - HEVC: at least one VPS, one SPS, and one PPS
    pub has_parameter_sets: bool,
    /// Number of VCL slice NAL units found in the access unit.
    pub vcl_nal_count: u32,
    /// Total number of valid NAL units parsed from the access unit.
    pub total_nal_count: u32,
}

/// Finds `(start_code_begin, nal_payload_begin)` of the next 3-byte (`00 00 01`) or 4-byte
/// (`00 00 00 01`) Annex-B start code at or after `from`.
fn find_next_start_code(data: &[u8], from: usize) -> Option<(usize, usize)> {
    let len = data.len();
    let mut i = from;
    while i + 2 < len {
        if data[i] == 0 && data[i + 1] == 0 {
            if data[i + 2] == 1 {
                return Some((i, i + 3));
            }
            if data[i + 2] == 0 && i + 3 < len && data[i + 3] == 1 {
                return Some((i, i + 4));
            }
        }
        i += 1;
    }
    None
}

fn push_unique_param_set(list: &mut Vec<Vec<u8>>, nal: &[u8]) {
    if !list.iter().any(|existing| existing.as_slice() == nal) {
        list.push(nal.to_vec());
    }
}

fn push_avcc_nal(dst: &mut Vec<u8>, nal: &[u8]) -> Result<(), MobileError> {
    let len = u32::try_from(nal.len())
        .map_err(|_| MobileError::invalid("NAL unit exceeds 32-bit AVCC length prefix."))?;
    dst.extend_from_slice(&len.to_be_bytes());
    dst.extend_from_slice(nal);
    Ok(())
}

/// Parses an Annex-B H.264 or HEVC access unit into parameter sets (`vps`/`sps`/`pps`),
/// Android `MediaCodec` `csd0`/`csd1`, and 4-byte big-endian length-prefixed `avcc_sample_data`
/// for iOS `VideoToolbox`.
#[uniffi::export]
pub fn parse_annex_b_access_unit(
    codec: MobileActiveVideoCodec,
    annex_b: Vec<u8>,
) -> Result<MobileParsedAccessUnit, MobileError> {
    if codec == MobileActiveVideoCodec::Tiles {
        return Err(MobileError::invalid(
            "Annex-B access unit parsing requires H.264 or HEVC codec.",
        ));
    }
    if annex_b.len() > MAX_ANNEX_B_ACCESS_UNIT_BYTES {
        return Err(MobileError::invalid(format!(
            "Annex-B access unit exceeds maximum size of {} MiB.",
            MAX_ANNEX_B_ACCESS_UNIT_BYTES / (1024 * 1024)
        )));
    }

    let mut vps: Vec<Vec<u8>> = Vec::new();
    let mut sps: Vec<Vec<u8>> = Vec::new();
    let mut pps: Vec<Vec<u8>> = Vec::new();
    let mut avcc_sample_data = Vec::with_capacity(annex_b.len());
    let mut is_idr = false;
    let mut vcl_nal_count = 0u32;
    let mut total_nal_count = 0u32;

    let mut cursor = find_next_start_code(&annex_b, 0);
    while let Some((_sc_start, nal_start)) = cursor {
        let next = find_next_start_code(&annex_b, nal_start);
        let mut nal_end = match next {
            Some((next_sc_start, next_nal_start)) => {
                // Trim any extra leading zero padding bytes (`0x00` stuffing per ISO/IEC
                // 14496-10 B.1.2) immediately preceding a 4-byte start code.
                let mut end = next_sc_start;
                if next_nal_start - next_sc_start == 4 {
                    while end > nal_start && annex_b[end - 1] == 0 {
                        end -= 1;
                    }
                }
                end
            }
            None => annex_b.len(),
        };

        // Trim trailing zero padding at EOF only when there are >= 3 consecutive trailing zeros
        // (zero-byte stream stuffing), preserving legitimate single/double trailing zero bytes.
        if next.is_none() {
            let mut trailing_zeros = 0usize;
            while nal_end > nal_start + trailing_zeros
                && annex_b[nal_end - 1 - trailing_zeros] == 0
            {
                trailing_zeros += 1;
            }
            if trailing_zeros >= 3 {
                nal_end -= trailing_zeros;
            }
        }

        if nal_end > nal_start {
            total_nal_count += 1;
            if total_nal_count as usize > MAX_ANNEX_B_NAL_UNITS {
                return Err(MobileError::invalid(format!(
                    "Annex-B access unit exceeds maximum NAL unit count ({MAX_ANNEX_B_NAL_UNITS})."
                )));
            }

            let nal = &annex_b[nal_start..nal_end];
            // ISO/IEC 14496-10 & 23008-2 require forbidden_zero_bit (MSB of byte 0) == 0.
            if (nal[0] & 0x80) == 0 {
                match codec {
                    MobileActiveVideoCodec::H264 => {
                        let nal_type = nal[0] & 0x1F;
                        match nal_type {
                            // Require at least 1 RBSP byte after the 1-byte H.264 NAL header.
                            7 if nal.len() >= 2 => push_unique_param_set(&mut sps, nal),
                            8 if nal.len() >= 2 => push_unique_param_set(&mut pps, nal),
                            5 => {
                                is_idr = true;
                                vcl_nal_count += 1;
                                push_avcc_nal(&mut avcc_sample_data, nal)?;
                            }
                            1..=4 => {
                                vcl_nal_count += 1;
                                push_avcc_nal(&mut avcc_sample_data, nal)?;
                            }
                            6 => {
                                // SEI carries optional timing/color metadata consumed by decoders.
                                push_avcc_nal(&mut avcc_sample_data, nal)?;
                            }
                            // AUD (9), EOSeq (10), EOStream (11), Filler (12), etc.: omit from AVCC.
                            _ => {}
                        }
                    }
                    MobileActiveVideoCodec::Hevc => {
                        // HEVC NAL unit header is strictly 2 bytes; safely skip truncated 1-byte NALs.
                        if nal.len() >= 2 {
                            let nal_type = (nal[0] >> 1) & 0x3F;
                            match nal_type {
                                // Require at least 1 RBSP byte after the 2-byte HEVC NAL header.
                                32 if nal.len() >= 3 => push_unique_param_set(&mut vps, nal),
                                33 if nal.len() >= 3 => push_unique_param_set(&mut sps, nal),
                                34 if nal.len() >= 3 => push_unique_param_set(&mut pps, nal),
                                16..=21 => {
                                    // IRAP random access pictures (BLA, IDR_W_RADL, IDR_N_LP, CRA).
                                    is_idr = true;
                                    vcl_nal_count += 1;
                                    push_avcc_nal(&mut avcc_sample_data, nal)?;
                                }
                                0..=31 => {
                                    vcl_nal_count += 1;
                                    push_avcc_nal(&mut avcc_sample_data, nal)?;
                                }
                                39 | 40 => {
                                    // PREFIX_SEI / SUFFIX_SEI
                                    push_avcc_nal(&mut avcc_sample_data, nal)?;
                                }
                                // AUD (35), EOS (36), EOB (37), FD (38), etc.: omit from HVCC.
                                _ => {}
                            }
                        }
                    }
                    MobileActiveVideoCodec::Tiles => unreachable!(),
                }
            }
        }

        cursor = next;
    }

    let (has_parameter_sets, csd0, csd1) = match codec {
        MobileActiveVideoCodec::H264 => {
            let complete = !sps.is_empty() && !pps.is_empty();
            let mut c0 = Vec::new();
            let mut c1 = Vec::new();
            if complete {
                for s in &sps {
                    c0.extend_from_slice(&ANNEX_B_START_CODE_4);
                    c0.extend_from_slice(s);
                }
                for p in &pps {
                    c1.extend_from_slice(&ANNEX_B_START_CODE_4);
                    c1.extend_from_slice(p);
                }
            }
            (complete, c0, c1)
        }
        MobileActiveVideoCodec::Hevc => {
            let complete = !vps.is_empty() && !sps.is_empty() && !pps.is_empty();
            let mut c0 = Vec::new();
            if complete {
                for v in &vps {
                    c0.extend_from_slice(&ANNEX_B_START_CODE_4);
                    c0.extend_from_slice(v);
                }
                for s in &sps {
                    c0.extend_from_slice(&ANNEX_B_START_CODE_4);
                    c0.extend_from_slice(s);
                }
                for p in &pps {
                    c0.extend_from_slice(&ANNEX_B_START_CODE_4);
                    c0.extend_from_slice(p);
                }
            }
            (complete, c0, Vec::new())
        }
        MobileActiveVideoCodec::Tiles => unreachable!(),
    };

    Ok(MobileParsedAccessUnit {
        codec,
        vps,
        sps,
        pps,
        csd0,
        csd1,
        avcc_sample_data,
        is_idr,
        has_parameter_sets,
        vcl_nal_count,
        total_nal_count,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deduplicates_param_sets_rejects_empty_rbsp_and_clears_incomplete_h264_csd() {
        // Duplicate SPS + 1-byte empty-RBSP PPS (0x68 alone) -> PPS rejected -> incomplete CSD.
        let incomplete = vec![
            0, 0, 0, 1, 0x67, 0x42, 0x00, 0x1E, // SPS #1
            0, 0, 0, 1, 0x67, 0x42, 0x00, 0x1E, // Duplicate SPS
            0, 0, 0, 1, 0x68, // Truncated 1-byte PPS (empty RBSP)
            0, 0, 0, 1, 0x65, 0x88, // IDR slice
        ];
        let parsed = parse_annex_b_access_unit(MobileActiveVideoCodec::H264, incomplete)
            .expect("parse incomplete H264");
        assert_eq!(parsed.sps.len(), 1, "duplicate SPS must be deduplicated");
        assert!(parsed.pps.is_empty(), "1-byte PPS with empty RBSP must be dropped");
        assert!(!parsed.has_parameter_sets);
        assert!(parsed.csd0.is_empty(), "incomplete H264 must not leak partial csd0");
        assert!(parsed.csd1.is_empty());

        // Complete SPS + PPS (with duplicates) produces clean single-copy CSD0 & CSD1.
        let complete = vec![
            0, 0, 0, 1, 0x67, 0x42, 0x00, 0x1E,
            0, 0, 0, 1, 0x67, 0x42, 0x00, 0x1E,
            0, 0, 0, 1, 0x68, 0xCE, 0x3C, 0x80,
            0, 0, 0, 1, 0x68, 0xCE, 0x3C, 0x80,
            0, 0, 0, 1, 0x65, 0x88,
        ];
        let parsed_ok = parse_annex_b_access_unit(MobileActiveVideoCodec::H264, complete)
            .expect("parse complete H264");
        assert_eq!(parsed_ok.sps.len(), 1);
        assert_eq!(parsed_ok.pps.len(), 1);
        assert!(parsed_ok.has_parameter_sets);
        assert_eq!(parsed_ok.csd0, vec![0, 0, 0, 1, 0x67, 0x42, 0x00, 0x1E]);
        assert_eq!(parsed_ok.csd1, vec![0, 0, 0, 1, 0x68, 0xCE, 0x3C, 0x80]);
    }
}
