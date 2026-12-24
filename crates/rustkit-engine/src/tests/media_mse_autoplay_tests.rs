//! `autoplay` on a `<video>` attached to a MediaSource: it starts like a file's, when the data is
//! there and the autoplay policy lets it (muted, or after a user activation).
//!
//! Oracle: Chrome for Testing 148.0.7778.216 through `tools/parity_oracle/media_mse_autoplay_log.mjs`,
//! receipt `docs/diagnostics/2026-12-23/media_mse_autoplay_cft148.json`; the same cases run here.

use crate::media_mse_attach_tests::Page;

const RECEIPT: &str = include_str!("../../../../docs/diagnostics/2026-12-23/media_mse_autoplay_cft148.json");
const CASES: &str = include_str!("../../../../tools/parity_oracle/media_mse_autoplay_cases.js");

fn same_as_chrome(case: &str) -> serde_json::Value {
    let receipt: serde_json::Value = serde_json::from_str(RECEIPT).unwrap();
    assert_eq!(receipt["chrome"], "148.0.7778.216");
    let mut want = receipt["cases"][case].clone();
    assert!(want.is_object() && want["failed"].is_null(), "{case}: {want}");
    let mut page = Page::open();
    page.engine.execute_script(page.view, CASES).expect("cases");
    let mut ours = page.case(&format!("return await AUTOPLAY_CASES.{case}();"));
    // That no gesture helped Chrome is read from `navigator.userActivation`, which we do not have.
    assert_eq!(want["gesture"], false, "{case}: the receipt itself");
    for answer in [&mut want, &mut ours] {
        answer.as_object_mut().expect("answer").remove("gesture");
    }
    assert_eq!(ours, want, "{case}");
    ours
}

#[test]
fn a_muted_video_on_a_media_source_starts_by_itself() {
    assert_eq!(same_as_chrome("muted")["moved"], true);
    same_as_chrome("muted_set_when_attached");
}

#[test]
fn autoplay_set_on_a_ready_video_answers_as_chrome() {
    same_as_chrome("muted_set_when_ready");
}

#[test]
fn a_video_with_sound_does_not_start_without_a_gesture() {
    assert_eq!(same_as_chrome("sound")["paused"], true);
    assert_eq!(same_as_chrome("sound_play")["played"], "NotAllowedError");
}

#[test]
fn a_video_script_paused_first_does_not_start_by_itself() {
    same_as_chrome("paused_by_script");
}
