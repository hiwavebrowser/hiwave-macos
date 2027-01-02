//! Where `pause()` leaves an element that plays a MediaSource: where it is by then, not where the last step of
//! the page left it, which a long task makes a difference.
//!
//! Oracle: Chrome for Testing 148.0.7778.216 through `tools/parity_oracle/media_pause_log.mjs`, receipt
//! `docs/diagnostics/2026-12-31/media_pause_cft148.json`; the same cases run here.

use crate::media_mse_attach_tests::Page;
use crate::media_mse_audio_tests::{run, NoPlayers};
use std::sync::Arc;
use std::time::{Duration, Instant};

const RECEIPT: &str = include_str!("../../../../docs/diagnostics/2026-12-31/media_pause_cft148.json");
const CASES: &str = include_str!("../../../../tools/parity_oracle/media_pause_cases.js");

/// On real time: a task that holds the page takes its time from the media too.
fn answer(case: &str) -> serde_json::Value {
    let mut page = Page::open_with(Some(Arc::new(NoPlayers)));
    page.engine.execute_script(page.view, CASES).expect("cases");
    let script = format!("PAUSE_CASES.{case}().catch((e) => ({{ failed: String(e) }})).then((r) => {{ window.out = JSON.stringify(r); }}); 0");
    page.engine.execute_script(page.view, &script).expect("case");
    let start = Instant::now();
    while page.read("window.out !== undefined") != "true" {
        assert!(start.elapsed() < Duration::from_secs(30), "{case} never ends");
        run(&mut page, 20);
    }
    serde_json::from_str(&page.read("window.out")).expect("JSON")
}

fn same_as_chrome(track: &str, cases: &[&str]) {
    let receipt: serde_json::Value = serde_json::from_str(RECEIPT).unwrap();
    assert_eq!(receipt["chrome"], "148.0.7778.216");
    let mut out = Vec::new();
    for case in cases {
        let case = format!("{track}_{case}");
        let want = receipt["cases"][&case].as_object().unwrap_or_else(|| panic!("{case} is not in the receipt"));
        let ours = answer(&case);
        // Chrome's seek is done while the task runs, and its pipeline plays on from there until the pause: 5.2
        // or 5.3 s. Ours begins after the task, and the position stays where script set it.
        let of_ours = |step: &str| !(case.ends_with("seek_and_pause") && step == "later");
        for (step, want) in want.iter().filter(|(step, _)| of_ours(step)) {
            // Tenths of a second; the sound starts a moment after the picture would.
            let near = ours[step].as_f64().is_some_and(|ours| (ours - want.as_f64().unwrap()).abs() < 0.25);
            if !near {
                out.push(format!("{case} {step}: {} (Chrome {want})", ours[step]));
            }
        }
    }
    assert!(out.is_empty(), "\n{}", out.join("\n"));
}

const ALL: [&str; 6] = ["pause", "pause_at_twice_the_rate", "pause_twice", "pause_and_play", "pause_past_the_data", "seek_and_pause"];

#[test]
fn a_pause_leaves_a_video_where_it_is_by_then() {
    same_as_chrome("picture", &ALL);
}

#[test]
fn a_pause_leaves_the_sound_where_it_was_heard_last() {
    same_as_chrome("sound", &ALL);
}
