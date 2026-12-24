//! Text tracks made by script (`addTextTrack`): the list, the tracks, their cues and the cue events
//! as a video plays (rustkit-bindings `web_text_tracks.js`).
//!
//! Oracle: Chrome for Testing 148.0.7778.216 through `tools/parity_oracle/text_tracks_log.mjs`,
//! receipt `docs/diagnostics/2026-12-23/text_tracks_cft148.json`; the same cases run here.

use crate::media_mse_attach_tests::Page;

const RECEIPT: &str = include_str!("../../../../docs/diagnostics/2026-12-23/text_tracks_cft148.json");
const CASES: &str = include_str!("../../../../tools/parity_oracle/text_tracks_cases.js");

fn same_as_chrome(case: &str) {
    let receipt: serde_json::Value = serde_json::from_str(RECEIPT).unwrap();
    assert_eq!(receipt["chrome"], "148.0.7778.216");
    let want = receipt["cases"][case].clone();
    assert!(!want.is_null() && want["failed"].is_null(), "{case}: {want}");
    let mut page = Page::open();
    page.engine.execute_script(page.view, CASES).expect("cases");
    let ours = page.case(&format!("return await TEXT_TRACK_CASES.{case}();"));
    assert_eq!(ours, want, "{case}");
}

#[test]
fn a_video_has_an_empty_text_track_list() {
    same_as_chrome("empty_list");
}

#[test]
fn a_track_made_by_script_is_listed_and_announced() {
    same_as_chrome("add_track");
}

#[test]
fn a_disabled_track_hides_its_cues_and_the_list_hears_of_it() {
    same_as_chrome("modes");
}

#[test]
fn cues_stay_in_time_order() {
    same_as_chrome("cue_lists");
}

#[test]
fn a_vtt_cue_checks_what_it_is_given() {
    same_as_chrome("vtt_cue");
}

#[test]
fn cue_text_becomes_html() {
    same_as_chrome("cue_html");
}

// H.264 through AVFoundation: macOS only.
#[cfg(target_os = "macos")]
#[test]
fn cues_start_and_end_as_the_video_plays() {
    same_as_chrome("cues_while_playing");
    same_as_chrome("pause_on_exit");
}

#[cfg(target_os = "macos")]
#[test]
fn a_seek_changes_the_active_cues() {
    same_as_chrome("cues_after_a_seek");
}

#[cfg(target_os = "macos")]
#[test]
fn a_disabled_track_has_no_cue_events() {
    same_as_chrome("a_disabled_track_is_silent");
}

#[cfg(target_os = "macos")]
#[test]
fn a_cue_added_or_removed_at_the_current_time_counts_at_once() {
    same_as_chrome("a_cue_added_or_removed_now");
}
