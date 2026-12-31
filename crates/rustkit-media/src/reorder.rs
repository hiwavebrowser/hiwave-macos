//! How many decoded pictures a stream makes its decoder hold back: with frames coded in another
//! order than they are shown, a picture is ready before the ones shown ahead of it. Read from the
//! sequence parameter set in the decoder configuration (H.264: ITU-T H.264 §7.3.2.1 and Annex E;
//! HEVC: ITU-T H.265 §7.3.2.2).

use crate::fmp4::Codec;

/// The most pictures either codec lets a decoder hold.
pub const MOST_HELD_BACK: usize = 16;

/// How many pictures of a stream with this configuration can be out before the one to show next:
/// what the stream says, or else what its level allows. [`MOST_HELD_BACK`] when the configuration
/// does not read, 0 for a codec without pictures.
pub fn pictures_held_back(codec: &Codec) -> usize {
    let read = match codec {
        Codec::Avc(avcc) => avc_sps(avcc).and_then(|sps| avc_held_back(&sps)),
        Codec::Hevc(hvcc) => hevc_sps(hvcc).and_then(|sps| hevc_held_back(&sps)),
        Codec::Aac(_) | Codec::Other(_) => return 0,
    };
    read.map_or(MOST_HELD_BACK, |n| n.min(MOST_HELD_BACK))
}

/// A NAL unit's payload without its emulation prevention bytes (00 00 03 is 00 00).
fn payload(nal: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(nal.len());
    let mut zeros = 0;
    for &byte in nal {
        if zeros >= 2 && byte == 3 {
            zeros = 0;
            continue;
        }
        zeros = if byte == 0 { zeros + 1 } else { 0 };
        out.push(byte);
    }
    out
}

/// The first SPS of an `avcC` payload, after its one header byte.
fn avc_sps(avcc: &[u8]) -> Option<Vec<u8>> {
    if avcc.get(5)? & 0x1f == 0 {
        return None;
    }
    let len = usize::from(u16::from_be_bytes([*avcc.get(6)?, *avcc.get(7)?]));
    Some(payload(avcc.get(8..8usize.checked_add(len)?)?.get(1..)?))
}

/// The first SPS (NAL type 33) of an `hvcC` payload, after its two header bytes.
fn hevc_sps(hvcc: &[u8]) -> Option<Vec<u8>> {
    let mut at = 23;
    for _ in 0..*hvcc.get(22)? {
        let kind = hvcc.get(at)? & 0x3f;
        let count = u16::from_be_bytes([*hvcc.get(at + 1)?, *hvcc.get(at + 2)?]);
        at += 3;
        for _ in 0..count {
            let len = usize::from(u16::from_be_bytes([*hvcc.get(at)?, *hvcc.get(at + 1)?]));
            let nal = hvcc.get(at + 2..at + 2 + len)?;
            if kind == 33 {
                return Some(payload(nal.get(2..)?));
            }
            at += 2 + len;
        }
    }
    None
}

/// Reads bits, most significant first. `None` past the end.
struct Bits<'a> {
    data: &'a [u8],
    at: usize,
}

impl Bits<'_> {
    fn bit(&mut self) -> Option<bool> {
        let byte = *self.data.get(self.at / 8)?;
        let bit = byte >> (7 - self.at % 8) & 1 == 1;
        self.at += 1;
        Some(bit)
    }

    /// `n` bits (at most 32).
    fn bits(&mut self, n: u32) -> Option<u32> {
        (0..n).try_fold(0u32, |value, _| Some(value << 1 | u32::from(self.bit()?)))
    }

    fn skip(&mut self, n: usize) -> Option<()> {
        self.at = self.at.checked_add(n).filter(|at| *at <= self.data.len() * 8)?;
        Some(())
    }

    /// An unsigned Exp-Golomb code, ue(v).
    fn ue(&mut self) -> Option<u32> {
        let mut zeros = 0;
        while !self.bit()? {
            zeros += 1;
            if zeros > 31 {
                return None;
            }
        }
        Some((1u32 << zeros) - 1 + self.bits(zeros)?)
    }

    /// A signed one, se(v).
    fn se(&mut self) -> Option<i64> {
        let code = i64::from(self.ue()?);
        Some(if code % 2 == 1 { (code + 1) / 2 } else { -(code / 2) })
    }
}

fn avc_held_back(sps: &[u8]) -> Option<usize> {
    let mut b = Bits { data: sps, at: 0 };
    let profile = b.bits(8)?;
    let constraints = b.bits(8)?;
    let level = b.bits(8)?;
    b.ue()?; // seq_parameter_set_id
    if [100, 110, 122, 244, 44, 83, 86, 118, 128, 138, 139, 134, 135].contains(&profile) {
        let chroma = b.ue()?;
        if chroma == 3 {
            b.skip(1)?;
        }
        b.ue()?; // bit_depth_luma_minus8
        b.ue()?; // bit_depth_chroma_minus8
        b.skip(1)?; // qpprime_y_zero_transform_bypass_flag
        if b.bit()? {
            for list in 0..if chroma == 3 { 12 } else { 8 } {
                if b.bit()? {
                    avc_scaling_list(&mut b, if list < 6 { 16 } else { 64 })?;
                }
            }
        }
    }
    b.ue()?; // log2_max_frame_num_minus4
    let order = b.ue()?; // pic_order_cnt_type
    match order {
        0 => {
            b.ue()?;
        }
        1 => {
            b.skip(1)?;
            b.se()?;
            b.se()?;
            for _ in 0..b.ue()?.min(255) {
                b.se()?;
            }
        }
        _ => {}
    }
    b.ue()?; // max_num_ref_frames
    b.skip(1)?; // gaps_in_frame_num_value_allowed_flag
    let width = b.ue()?.checked_add(1)?;
    let map_height = b.ue()?.checked_add(1)?;
    let frames_only = b.bit()?;
    if !frames_only {
        b.skip(1)?;
    }
    b.skip(1)?; // direct_8x8_inference_flag
    if b.bit()? {
        for _ in 0..4 {
            b.ue()?;
        }
    }
    let height = map_height.checked_mul(if frames_only { 1 } else { 2 })?;
    if order == 2 {
        // Shown in the order they are coded.
        return Some(0);
    }
    // A VUI that does not read says nothing: the level decides then too.
    if b.bit()? {
        if let Some(Some(said)) = avc_vui_reorder(&mut b) {
            return Some(said as usize);
        }
    }
    // Intra profiles (constraint_set3_flag) refer to no other picture (§E.2.1).
    if constraints & 0x10 != 0 && [44, 86, 100, 110, 122, 244].contains(&profile) {
        return Some(0);
    }
    let one_b = level == 9 || (level == 11 && constraints & 0x10 != 0 && [66, 77, 88].contains(&profile));
    let macroblocks = match level {
        _ if one_b => 396,
        10 => 396,
        11 => 900,
        12 | 13 | 20 => 2_376,
        21 => 4_752,
        22 | 30 => 8_100,
        31 => 18_000,
        32 => 20_480,
        40 | 41 => 32_768,
        42 => 34_816,
        50 => 110_400,
        51 | 52 => 184_320,
        60..=62 => 696_320,
        _ => return None,
    };
    Some((macroblocks / width.checked_mul(height)?.max(1)) as usize)
}

fn avc_scaling_list(b: &mut Bits, size: u32) -> Option<()> {
    let (mut last, mut next) = (8i64, 8i64);
    for _ in 0..size {
        if next != 0 {
            next = (last + b.se()? + 256).rem_euclid(256);
        }
        if next != 0 {
            last = next;
        }
    }
    Some(())
}

/// `max_num_reorder_frames` of a VUI, `Some(None)` where it does not say.
fn avc_vui_reorder(b: &mut Bits) -> Option<Option<u32>> {
    if b.bit()? && b.bits(8)? == 255 {
        b.skip(32)?; // Extended_SAR
    }
    if b.bit()? {
        b.skip(1)?; // overscan_appropriate_flag
    }
    if b.bit()? {
        b.skip(4)?; // video_format, video_full_range_flag
        if b.bit()? {
            b.skip(24)?;
        }
    }
    if b.bit()? {
        b.ue()?; // chroma sample location
        b.ue()?;
    }
    if b.bit()? {
        b.skip(65)?; // timing
    }
    let nal_hrd = b.bit()?;
    if nal_hrd {
        avc_hrd(b)?;
    }
    let vcl_hrd = b.bit()?;
    if vcl_hrd {
        avc_hrd(b)?;
    }
    if nal_hrd || vcl_hrd {
        b.skip(1)?; // low_delay_hrd_flag
    }
    b.skip(1)?; // pic_struct_present_flag
    if !b.bit()? {
        return Some(None);
    }
    b.skip(1)?; // motion_vectors_over_pic_boundaries_flag
    for _ in 0..4 {
        b.ue()?;
    }
    b.ue().map(Some)
}

fn avc_hrd(b: &mut Bits) -> Option<()> {
    let count = b.ue()?.min(31) + 1;
    b.skip(8)?;
    for _ in 0..count {
        b.ue()?;
        b.ue()?;
        b.skip(1)?;
    }
    b.skip(20)
}

fn hevc_held_back(sps: &[u8]) -> Option<usize> {
    let mut b = Bits { data: sps, at: 0 };
    b.skip(4)?; // sps_video_parameter_set_id
    let sub_layers = b.bits(3)?; // sps_max_sub_layers_minus1
    b.skip(1)?;
    b.skip(96)?; // general profile, tier and level
    let present: Vec<(bool, bool)> = (0..sub_layers).map(|_| Some((b.bit()?, b.bit()?))).collect::<Option<_>>()?;
    if sub_layers > 0 {
        b.skip(2 * (8 - sub_layers as usize))?;
    }
    for (profile, level) in present {
        b.skip(usize::from(profile) * 88 + usize::from(level) * 8)?;
    }
    b.ue()?; // sps_seq_parameter_set_id
    if b.ue()? == 3 {
        b.skip(1)?;
    }
    b.ue()?; // width
    b.ue()?; // height
    if b.bit()? {
        for _ in 0..4 {
            b.ue()?;
        }
    }
    b.ue()?; // bit depths
    b.ue()?;
    b.ue()?; // log2_max_pic_order_cnt_lsb_minus4
    let each = b.bit()?; // sps_sub_layer_ordering_info_present_flag
    let mut most = 0;
    for _ in if each { 0 } else { sub_layers }..=sub_layers {
        b.ue()?;
        most = b.ue()?; // sps_max_num_reorder_pics: the highest sub-layer's counts
        b.ue()?;
    }
    Some(most as usize)
}

#[cfg(test)]
#[path = "tests/reorder_tests.rs"]
mod tests;
