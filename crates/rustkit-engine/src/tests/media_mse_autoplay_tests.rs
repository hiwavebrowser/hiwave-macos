//! `autoplay` on a `<video>` attached to a MediaSource: it starts like a file's, when the data is
//! there and the autoplay policy lets it (muted, or after a user activation).
//!
//! Oracle: Chrome for Testing 148.0.7778.216 through `tools/parity_oracle/media_mse_autoplay_log.mjs`,
//! receipt `docs/diagnostics/2026-12-23/media_mse_autoplay_cft148.json`; the same cases run here.

use crate::media_mse_attach_tests::Page;
use rustkit_media::host::SilentHost;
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

/// `play()` before there is data, as a player on a page does it: it waits for the data and starts.
/// With a media host, as in the app; without one `play()` on an element with no MediaSource yet is
/// refused.
fn early_play(case: &str) {
    early_play_but(case, &[]);
}

fn without(ours: &mut serde_json::Value, want: &mut serde_json::Value, but: &[&str]) {
    for answer in [want, ours] {
        let order = answer["order"].as_array_mut().expect("order");
        order.retain(|entry| !but.contains(&entry.as_str().unwrap_or_default()));
    }
}

/// `early_play` without the entries `but` of the order.
fn early_play_but(case: &str, but: &[&str]) {
    let receipt: serde_json::Value = serde_json::from_str(RECEIPT).unwrap();
    let mut want = receipt["cases"][case].clone();
    assert!(want["order"].is_array(), "{case}: {want}");
    let mut page = Page::open_with(Some(Arc::new(SilentHost)));
    page.engine.execute_script(page.view, CASES).expect("cases");
    let mut ours = page.case(&format!("return await AUTOPLAY_CASES.{case}();"));
    without(&mut ours, &mut want, but);
    assert_eq!(ours, want, "{case}");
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

#[test]
fn another_source_while_one_plays_goes_on_playing() {
    early_play("another_source_while_it_plays");
    early_play("another_source_before_the_first_play");
}

/// Chrome runs two loads here and drops the first one's `abort` with its other tasks; here it is one.
#[test]
fn a_load_between_the_source_and_the_play_keeps_the_play() {
    early_play_but("load_between_the_source_and_play", &["abort"]);
}

/// Without a call after the new `src`, the old promise ends with the load's first event, not before it.
#[test]
fn a_play_long_after_another_source_waits_for_the_data() {
    early_play_but("play_a_while_after_another_source", &["<play AbortError>"]);
}

#[test]
fn a_pause_after_another_source_and_a_play_holds() {
    early_play("pause_after_another_source_and_play");
}

/// Chrome's second `load()` finds the first one waiting for a source and fires `emptied`; here they are one.
#[test]
fn an_empty_element_given_a_source_and_played_in_one_task_plays() {
    early_play("the_source_and_play_on_an_empty_element");
    early_play_but("load_then_the_source_and_play", &["emptied"]);
}

/// A load that comes after the play() ends it: the video stays paused when its data is there. The first
/// resource's `abort` fires here and not in Chrome.
#[test]
fn a_load_after_the_play_ends_it() {
    for case in [
        "a_load_after_another_source_and_play",
        "a_play_between_a_load_and_another_source",
        "two_sources_and_a_load",
        "what_a_load_after_the_calls_keeps",
    ] {
        early_play_but(case, &["abort"]);
    }
}

/// Taken back, the source is loaded again, and a MediaSource attaches once (Chrome's order; `abort` as above).
#[test]
fn a_source_taken_back_is_loaded_again() {
    early_play_but("a_source_taken_back", &["abort"]);
}

/// Taken back with no call after it, no load comes here: what plays plays on, and play() is answered.
#[test]
fn a_play_after_a_load_that_did_not_come_is_answered() {
    let mut page = Page::open_with(Some(Arc::new(SilentHost)));
    page.engine.execute_script(page.view, CASES).expect("cases");
    let ours = page.case(
        "const r = new Rig(); await r.open(); r.add('video/mp4; codecs=\"avc1.42E01E, mp4a.40.2\"'); \
         await r.append(0, '/av/init.mp4'); for (const s of ['seg1', 'seg2', 'seg3']) await r.append(0, `/av/${s}.m4s`); \
         const ended = (p) => Promise.race([p.then(() => 'played', (e) => e.name), sleep(1000).then(() => 'nothing')]); \
         const first = await ended(r.v.play()), url = r.v.src; \
         r.v.src = URL.createObjectURL(new MediaSource()); const second = ended(r.v.play()); r.v.src = url; \
         return { first, second: await second, third: await ended(r.v.play()), paused: r.v.paused };",
    );
    assert_eq!(ours, serde_json::json!({"first": "played", "second": "played", "third": "played", "paused": false}));
}

/// One that plays leaves the document in the task that gave it something else to load and called play():
/// the load comes, the play() is that resource's, and the pause for leaving comes last.
fn left(case: &str) {
    left_but(case, &[]);
}

/// `left` without the entries `but` of the order.
fn left_but(case: &str, but: &[&str]) {
    let receipt: serde_json::Value = serde_json::from_str(RECEIPT).unwrap();
    let mut want = receipt["cases"][case].clone();
    let mut page = Page::open_with(Some(Arc::new(SilentHost)));
    page.engine.execute_script(page.view, CASES).expect("cases");
    let mut ours = page.case(&format!("return await AUTOPLAY_CASES.{case}();"));
    without(&mut ours, &mut want, but);
    assert_eq!(ours, want, "{case}");
    let media = &page.engine.views[&page.view].media;
    assert!(!media.awaits_load(), "{case}: calls are left");
    assert!(!media.audible(), "{case}");
}

#[test]
fn a_video_that_leaves_after_another_source_and_a_play_stays_paused() {
    left("left_after_another_source_and_play");
    left("left_after_what_a_player_sets");
}

#[test]
fn a_video_that_leaves_after_a_load_and_a_play_stays_paused() {
    // The source cannot be attached a second time: its error comes at once here, before the pause.
    left_but("left_after_a_load_and_play", &["error", "pause", "<play AbortError>", "<play NotSupportedError>"]);
}

#[test]
fn a_video_put_back_at_once_plays_and_later_stays_paused() {
    left("left_and_put_back_at_once");
    left("left_and_put_back_later");
}

/// Its source taken back too, no load comes here (Chrome loads it twice): it pauses where it is.
#[test]
fn a_video_that_leaves_with_its_source_taken_back_stays_paused() {
    let mut page = Page::open_with(Some(Arc::new(SilentHost)));
    page.engine.execute_script(page.view, CASES).expect("cases");
    let ours = page.case(
        "const out = await AUTOPLAY_CASES.left_after_a_source_taken_back(), at = window.__rig.v.currentTime; await sleep(300); \
         return { paused: out.state.paused, still: window.__rig.v.currentTime === at, \
         play: out.order.filter((l) => l[0] === '<'), last: out.order.filter((l) => l[0] !== '<').pop() };",
    );
    assert_eq!(ours, serde_json::json!({"paused": true, "still": true, "play": ["<play AbortError>"], "last": "pause"}));
}
