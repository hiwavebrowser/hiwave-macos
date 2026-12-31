//! `autoplay` on a `<video>` attached to a MediaSource: it starts like a file's, when the data is
//! there and the autoplay policy lets it (muted, or after a user activation).
//!
//! Oracle: Chrome for Testing 148.0.7778.216 through `tools/parity_oracle/media_mse_autoplay_log.mjs`,
//! receipt `docs/diagnostics/2026-12-23/media_mse_autoplay_cft148.json`; the same cases run here.

use crate::media_mse_attach_tests::Page;
use rustkit_media::host::{Command, MediaBackend, PlayerId, Snapshot};
use std::sync::Arc;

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

/// Before the first source there is no autoplay to end (a file: media_play_tests).
#[test]
fn a_pause_before_the_source_does_not_end_the_autoplay() {
    assert_eq!(same_as_chrome("paused_before_the_source")["moved"], true);
}

#[test]
fn a_seek_that_reaches_the_first_data_starts_it() {
    assert_eq!(same_as_chrome("seek_to_the_data")["moved"], true);
}

#[test]
fn a_seek_back_from_the_end_does_not_start_it() {
    let ours = same_as_chrome("ended_then_seek");
    assert_eq!((&ours["ended"], &ours["paused"]), (&true.into(), &true.into()));
}

/// The order of the events is not compared: with sound, Chrome starts before `canplaythrough`,
/// here `play` always comes after it, as for a file.
#[test]
fn a_video_with_sound_starts_by_itself_after_a_gesture() {
    let receipt: serde_json::Value = serde_json::from_str(RECEIPT).unwrap();
    let want = &receipt["cases"]["sound_after_a_gesture"];
    assert_eq!(want["gesture"], true, "{want}");
    let mut page = Page::open();
    page.engine.execute_script(page.view, CASES).expect("cases");
    page.engine.views[&page.view].bindings.as_ref().unwrap().notify_user_activation();
    let ours = page.case("return await AUTOPLAY_CASES.sound_after_a_gesture();");
    for key in ["paused", "moved", "rs"] {
        assert_eq!(ours[key], want[key], "{key}: {ours}");
    }
}

struct NoPlayers;

impl MediaBackend for NoPlayers {
    fn send(&self, _: Command) {}
    fn drain(&self, _: PlayerId) -> Vec<Snapshot> {
        Vec::new()
    }
}

/// `play()` before there is data, as a player on a page does it: it waits for the data and starts.
/// With a media host, as in the app; without one `play()` on an element with no MediaSource yet is
/// refused.
fn early_play(case: &str) {
    let receipt: serde_json::Value = serde_json::from_str(RECEIPT).unwrap();
    let want = &receipt["cases"][case];
    assert_eq!(want["moved"], true, "{case}: {want}");
    let mut page = Page::open_with(Some(Arc::new(NoPlayers)));
    page.engine.execute_script(page.view, CASES).expect("cases");
    let ours = page.case(&format!("return await AUTOPLAY_CASES.{case}();"));
    assert_eq!(&ours, want, "{case}");
}

#[test]
fn a_play_in_the_task_that_sets_the_source_waits_for_the_data() {
    early_play("play_with_the_source");
}

#[test]
fn a_play_before_there_is_a_source_waits_for_the_data() {
    early_play("play_before_the_source");
}

#[test]
fn a_play_on_an_open_empty_source_waits_for_the_data() {
    early_play("play_when_open");
}

#[test]
fn another_source_ends_the_first_play_and_the_second_waits() {
    early_play("play_then_another_source");
}
