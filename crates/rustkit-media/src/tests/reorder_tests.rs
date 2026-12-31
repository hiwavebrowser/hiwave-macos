//! Sequence parameter sets written by x264, x265 and Apple's encoders for streams whose number of
//! reordered frames is known (ffprobe's `has_b_frames`).

use super::*;

fn bytes(hex: &str) -> Vec<u8> {
    (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16).expect("hex")).collect()
}

fn avc(sps: &str) -> Codec {
    let sps = bytes(sps);
    let mut avcc = vec![1, sps[1], sps[2], sps[3], 0xff, 0xe1];
    avcc.extend((sps.len() as u16).to_be_bytes());
    avcc.extend(sps);
    Codec::Avc(avcc)
}

/// An `hvcC` payload with a VPS array before the SPS.
fn hevc(sps: &str) -> Codec {
    let sps = bytes(sps);
    let mut hvcc = vec![0; 22];
    hvcc.push(2);
    hvcc.extend([32, 0, 1, 0, 3, 0x40, 1, 0xff]);
    hvcc.extend([33, 0, 1]);
    hvcc.extend((sps.len() as u16).to_be_bytes());
    hvcc.extend(sps);
    Codec::Hevc(hvcc)
}

const X264_THREE_B: &str = "67640028acd940780227e5c044000003000400000300f03c60c658";
const X265_FOUR_B: &str = "420101016000000300900000030000030078a003c08010e596566924caf0168080000003008000000f04";
const APPLE_AVC: &str = "27640028ac56501e0089f950";

#[test]
fn a_stream_says_how_many_pictures_it_holds_back() {
    for (what, codec, want) in [
        ("x264, no B-frames", avc("6764000dacb20283f60220000003002000000781e28549"), 0),
        ("x264, baseline", avc("6742c00dd90141fb0110000003001000000303c0f142a480"), 0),
        ("x264, one B-frame", avc("6764000dace40507ec0440000003004000000f03c50a4480"), 1),
        ("x264, B-frames that others refer to", avc(X264_THREE_B), 2),
        ("x264, with a buffering period", avc("6764000dacd94141fb016a02020280000003008000001e301000f420003d09498600f1429960"), 2),
        ("x265, no B-frames", hevc("42010101600000030090000003000003003ca00a080f16592a4932bc05a020000003002000000303c1"), 0),
        ("x265, B-frames that others refer to", hevc(X265_FOUR_B), 2),
        ("Apple HEVC", hevc("420101016000000300b00000030000030078a003c0801107cb881bb916452ffcb9fc4feb016a04040401"), 0),
    ] {
        assert_eq!(pictures_held_back(&codec), want, "{what}");
    }
}

/// Level 4 allows 32,768 macroblocks: four pictures of 120 x 68.
#[test]
fn a_stream_that_does_not_say_may_hold_what_its_level_allows() {
    assert_eq!(pictures_held_back(&avc(APPLE_AVC)), 4);
}

#[test]
fn a_configuration_that_does_not_read_may_hold_the_most() {
    for whole in [avc(APPLE_AVC), avc(X264_THREE_B), hevc(X265_FOUR_B)] {
        let (Codec::Avc(data) | Codec::Hevc(data)) = &whole else { unreachable!() };
        for end in 0..data.len() {
            let cut = match &whole {
                Codec::Avc(_) => Codec::Avc(data[..end].to_vec()),
                _ => Codec::Hevc(data[..end].to_vec()),
            };
            assert_eq!(pictures_held_back(&cut), MOST_HELD_BACK, "the first {end} bytes");
        }
    }
    assert_eq!(pictures_held_back(&avc("67ff00ffffffffffffffffffffffff")), MOST_HELD_BACK);
    assert_eq!(pictures_held_back(&avc(&format!("67640028{}", "00".repeat(40)))), MOST_HELD_BACK);
}

#[test]
fn a_codec_without_pictures_holds_none() {
    assert_eq!(pictures_held_back(&Codec::Aac(vec![0x12, 0x10])), 0);
    assert_eq!(pictures_held_back(&Codec::Other(*b"vp09")), 0);
}
