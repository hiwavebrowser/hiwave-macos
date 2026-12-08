//! Media segments a page builds field by field to hurt the parser (MEDIA-AVF M2, R1
//! of feat/mse-bindings): every `trun` of a fragment pointing at the same `mdat` bytes
//! (a few hundred kilobytes appended, a hundred megabytes held), and decode times near
//! `i64::MAX` (an add that overflows). Each must be the normal append error or a
//! bounded result, never a panic and never more bytes held than were appended.
//!
//! The segments are built here box by box: `segment` writes
//! `moof { mfhd, traf { tfhd, tfdt, trun* } } mdat`, with the fields under test chosen
//! by the caller. The builders are shared with `mse_fuzz.rs`'s semantic cases.
//!
//! Run by `cargo test -p rustkit-media --test mse_hostile`.

mod hostile;

use hostile::{fixture, segment, track_id, Segment};
use rustkit_media::mse::SourceBuffer;

fn fed_init() -> (SourceBuffer, u32) {
    let init = fixture("v64", "init.mp4");
    let mut sb = SourceBuffer::new();
    sb.append(&init).expect("init");
    (sb, track_id(&init))
}

#[test]
fn truns_over_the_same_mdat_bytes_hold_no_more_than_was_appended() {
    let (mut sb, id) = fed_init();
    let payload = 256 * 1024;
    // 400 truns, each one sample covering the whole mdat (data offset to its start).
    let seg = segment(Segment {
        track: id,
        size: payload as u32,
        truns: 400,
        count: 1,
        payload,
        ..Segment::default()
    });
    let room = sb.evict(0.0, seg.len());
    assert!(
        room,
        "the quota check sees an append of {} bytes",
        seg.len()
    );
    let _ = sb.append(&seg);
    assert!(
        sb.held_bytes() <= seg.len(),
        "held {} bytes after a {}-byte append",
        sb.held_bytes(),
        seg.len()
    );
}

#[test]
fn a_sample_count_past_the_mdat_is_an_error_not_a_loop() {
    let (mut sb, id) = fed_init();
    // One trun claiming 2^32 - 1 one-byte samples over 64 bytes.
    let seg = segment(Segment {
        track: id,
        size: 1,
        truns: 1,
        count: u32::MAX,
        payload: 64,
        ..Segment::default()
    });
    assert!(sb.append(&seg).is_err());
    assert_eq!(sb.held_bytes(), 0, "nothing of a refused segment is kept");
}

#[test]
fn a_decode_time_near_i64_max_is_an_append_error() {
    let (mut sb, id) = fed_init();
    let seg = segment(Segment {
        track: id,
        t0: i64::MAX as u64,
        size: 16,
        truns: 1,
        count: 2,
        payload: 64,
        ..Segment::default()
    });
    assert!(sb.append(&seg).is_err());
}

#[test]
fn a_composition_offset_past_i64_is_an_append_error() {
    let (mut sb, id) = fed_init();
    let seg = segment(Segment {
        track: id,
        t0: i64::MAX as u64 - 10,
        size: 16,
        truns: 1,
        count: 1,
        payload: 64,
        cto: Some(i32::MAX),
        ..Segment::default()
    });
    assert!(sb.append(&seg).is_err());
}

#[test]
fn a_decode_time_past_i64_is_an_append_error() {
    let (mut sb, id) = fed_init();
    // tfdt v1 is unsigned: u64::MAX does not fit a signed media time.
    let seg = segment(Segment {
        track: id,
        t0: u64::MAX,
        size: 16,
        truns: 1,
        count: 1,
        payload: 64,
        ..Segment::default()
    });
    assert!(sb.append(&seg).is_err());
}

#[test]
fn a_moof_followed_by_a_moof_is_an_append_error() {
    let (mut sb, id) = fed_init();
    let seg = segment(Segment {
        track: id,
        size: 16,
        truns: 1,
        count: 1,
        payload: 64,
        ..Segment::default()
    });
    // moof, moof, mdat: the first moof's data does not follow it.
    let moof_len = u32::from_be_bytes([seg[0], seg[1], seg[2], seg[3]]) as usize;
    let mut bad = seg[..moof_len].to_vec();
    bad.extend_from_slice(&seg);
    assert!(sb.append(&bad).is_err());
}
