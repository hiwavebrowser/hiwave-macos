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
    let ours = page.case_without_decoder(&format!("return await TEXT_TRACK_CASES.{case}();"));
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

#[cfg(target_os = "macos")]
#[test]
fn a_new_source_drops_the_active_cues() {
    same_as_chrome("cues_across_a_new_source");
}

/// The seek is made while the video plays: what lies between was not played.
#[cfg(target_os = "macos")]
#[test]
fn a_seek_while_playing_skips_the_cues_between() {
    same_as_chrome("a_seek_forward_while_playing");
    same_as_chrome("a_seek_over_a_cue_that_pauses");
    same_as_chrome("a_seek_back_while_playing");
}

#[cfg(target_os = "macos")]
#[test]
fn a_cue_shorter_than_a_step_still_starts_and_ends() {
    same_as_chrome("very_short_cues_while_playing");
}

#[cfg(target_os = "macos")]
#[test]
fn cues_can_change_while_the_video_plays() {
    same_as_chrome("changes_while_playing");
}

#[test]
fn the_interfaces_look_as_in_chrome() {
    same_as_chrome("the_interfaces");
}

/// A film's worth of cues: adding or removing one touches one index of the list, not all of them.
#[test]
fn a_cue_added_to_a_long_list_defines_one_index() {
    let mut page = Page::open();
    let got = page.case_without_decoder(
        "const t = document.createElement('video').addTextTrack('metadata'), real = Object.defineProperty; let n = 0;
         Object.defineProperty = (...a) => { n++; return real(...a); };
         const run = (f) => { n = 0; const at = performance.now(); f(); return [n, performance.now() - at]; };
         const add = run(() => { for (let i = 0; i < 2000; i++) t.addCue(new VTTCue(i, i + 1, 'x')); });
         const first = run(() => t.addCue(new VTTCue(0, 1, 'first')));
         const remove = run(() => { while (t.cues.length) t.removeCue(t.cues[0]); });
         Object.defineProperty = real;
         return { add, first, remove };",
    );
    println!("2,000 cues: [indexes defined, ms] {got}");
    let defined = |k: &str| got[k][0].as_u64().unwrap();
    assert!(defined("add") <= 2000 && defined("first") <= 1 && defined("remove") == 0, "{got}");
}
