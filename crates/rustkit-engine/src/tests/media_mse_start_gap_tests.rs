//! A small hole in a MediaSource's data does not stop playback, a wide one does. Before the first
//! data the limit is 1 s; between two segments it follows the frame rate.
//! Oracle: Chrome 148.0.7778.216, `tools/parity_oracle/media_mse_start_gap_log.mjs`, receipt
//! `docs/diagnostics/2026-12-23/media_mse_start_gap_cft148.json`; the cases are the oracle's.

use crate::media_mse_attach_tests::Page;

const RECEIPT: &str =
    include_str!("../../../../docs/diagnostics/2026-12-23/media_mse_start_gap_cft148.json");
const CASES: &str = include_str!("../../../../tools/parity_oracle/media_mse_start_gap_cases.js");
/// Our canvas draws no `<video>` yet: the picture is read from the presented frame.
/// The page is grey, which no frame of the fixture is.
const NO_CENTRE: &str = "Rig.prototype.centre = function () { return null; }; \
                         document.body.style.background = '#808080';";

/// Runs each case and compares `keys` of it with Chrome's answer; with `picture`, a frame of the
/// video is on screen at the end.
fn check(names: &[&str], keys: &[&str], picture: bool) {
    let receipt: serde_json::Value = serde_json::from_str(RECEIPT).unwrap();
    assert_eq!(receipt["chrome"], "148.0.7778.216");
    let mut wrong = Vec::new();
    for name in names {
        let want = &receipt["cases"][*name];
        assert!(want.is_object(), "no case {name}");
        let mut page = Page::open();
        page.engine
            .execute_script(page.view, &format!("{NO_CENTRE}{CASES}"))
            .expect("cases");
        let got = page.case(&format!("return START_GAP_CASES.{name}();"));
        for key in keys {
            let mut chrome = want[*key].clone();
            if let Some(at) = chrome.as_object_mut() {
                at.remove("picture");
            }
            let mut ours = got[*key].clone();
            if let Some(at) = ours.as_object_mut() {
                at.remove("picture");
            }
            if ours != chrome {
                wrong.push(format!("{name} {key}: {ours} (Chrome {chrome})"));
            }
        }
        if picture {
            // The video at (8, 8), 64x48, and the page beside it.
            let (video, beside) = (page.pixel(40, 32), page.pixel(150, 150));
            if want["picture"].is_array() && video == beside {
                wrong.push(format!("{name}: no picture ({video:?})"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn data_that_starts_within_a_second_plays_from_0() {
    let names = ["none", "b_frames", "b_frames_ended", "half", "nearly_one", "seek_before_the_start"];
    check(&names, &["ready", "played", "moved", "updated", "rs"], true);
    check(&["seek_back_to_zero"], &["seeked", "rs", "t"], false);
}

#[test]
fn data_that_starts_a_second_later_is_waited_for() {
    check(&["one", "more_than_one"], &["ready", "played", "moved", "updated", "rs"], false);
}

/// The second before the first data counts only for data that starts before 1 s.
#[test]
fn a_seek_before_data_that_starts_late_waits_for_it() {
    let keys = ["ready", "played", "moved", "updated", "rs"];
    check(&["more_than_one_half_before", "late_900ms_before", "late_half_before"], &keys, false);
    check(&["late_100ms_before"], &keys, true);
}

/// Where Chrome stops is not compared: its clock halts up to 0.13 s before the hole.
#[test]
fn a_hole_shorter_than_a_frame_is_played_over() {
    let short = ["over_30ms", "over_67ms", "over_30ms_25fps"];
    check(&short, &["at", "over", "updated"], true);
    let wide = ["over_120ms", "over_250ms", "over_half", "over_50ms_25fps", "over_67ms_25fps"];
    check(&wide, &["at", "over", "rs"], true);
}

/// Which picture that seek shows is tested in rustkit-media (mse.rs, `video_run`).
#[test]
fn a_seek_into_a_hole_ends_if_data_follows_within_two_frames() {
    let names = [
        "into_30ms", "into_67ms", "into_120ms", "into_half", "into_30ms_25fps", "into_120ms_25fps", "into_250ms_25fps",
    ];
    check(&names, &["at", "over"], false);
}

/// One frame of 2 s among frames of 40 ms: Chrome measures the hole after it by that frame.
#[test]
fn a_long_frame_hides_a_hole_as_in_chrome() {
    let names = [
        "long_last_half", "long_last_1500ms", "long_last_3s", "long_last_5s", "long_first_half", "long_first_1500ms",
        "long_first_3s", "long_first_5s", "long_removed_half", "long_removed_5s",
        "long_seek_3s_before", "long_seek_4500ms_before",
    ];
    check(&names, &["at"], false);
}
