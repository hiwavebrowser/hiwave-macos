//! What script reads of a media element straight after it sets `src` or calls `load()`, and a position set
//! before the metadata: where the element starts.
//!
//! Oracle: Chrome for Testing 148.0.7778.216 through `tools/parity_oracle/media_new_source_log.mjs`, receipt
//! `docs/diagnostics/2026-12-31/media_new_source_cft148.json`; the same cases run here.

use crate::media_mse_attach_tests::Page;
use rustkit_media::host::SilentHost;
use std::sync::Arc;

const RECEIPT: &str = include_str!("../../../../docs/diagnostics/2026-12-31/media_new_source_cft148.json");
const CASES: &str = include_str!("../../../../tools/parity_oracle/media_new_source_cases.js");

/// The cases whose answers differ from Chrome's, each with both answers where they differ.
fn differences(cases: &[&str]) -> Vec<String> {
    let receipt: serde_json::Value = serde_json::from_str(RECEIPT).unwrap();
    assert_eq!(receipt["chrome"], "148.0.7778.216");
    let mut out = Vec::new();
    for case in cases {
        let want = receipt["cases"][case].as_object().unwrap_or_else(|| panic!("{case} is not in the receipt"));
        let mut page = Page::open_with(Some(Arc::new(SilentHost)));
        page.engine.execute_script(page.view, CASES).expect("cases");
        let ours = page.case(&format!("return await NEW_SOURCE_CASES.{case}();"));
        assert!(ours["failed"].is_null(), "{case}: {ours}");
        // The silent player never says that a file's seek is done, so `before` differs there.
        let file = want.get("before").is_some_and(|b| b["source"] == "/color-steps.mp4");
        for (step, want) in want.iter().filter(|(step, _)| !(file && *step == "before")) {
            if &ours[step] != want {
                out.push(format!("{case} {step}:\n  ours   {}\n  Chrome {want}", ours[step]));
            }
        }
    }
    out
}

fn same_as_chrome(cases: &[&str]) {
    let out = differences(cases);
    assert!(out.is_empty(), "\n{}", out.join("\n"));
}

#[test]
fn a_new_source_reads_as_nothing_loaded_at_once() {
    same_as_chrome(&["another_source", "a_source_by_attribute", "the_same_source", "a_file_and_a_source", "the_first_source"]);
}

#[test]
fn a_new_source_ends_a_seek_a_play_the_end_and_an_error_at_once() {
    same_as_chrome(&["a_source_while_it_seeks", "a_source_while_it_plays", "a_source_at_the_end", "a_source_after_an_error"]);
}

#[test]
fn a_load_reads_as_nothing_loaded_at_once() {
    same_as_chrome(&["a_load", "the_source_removed_and_a_load", "a_load_of_nothing"]);
}

#[test]
fn a_source_that_is_removed_changes_nothing() {
    same_as_chrome(&["the_source_removed"]);
}

#[test]
fn a_new_duration_reads_at_once() {
    same_as_chrome(&["the_end_of_the_stream", "another_duration", "a_duration_before_the_data"]);
}

#[test]
fn an_empty_source_is_an_error() {
    same_as_chrome(&["an_empty_source"]);
}

#[test]
fn a_position_set_before_the_metadata_is_where_it_starts() {
    same_as_chrome(&[
        "a_position_after_the_source", "start_set_with_the_source", "start_set_when_open",
        "start_set_with_the_source_and_play", "start_set_with_another_source", "start_set_before_another_source",
        "start_set_past_the_end", "start_set_with_an_endless_source",
    ]);
}

#[test]
fn a_play_after_the_source_was_removed_plays_the_next() {
    same_as_chrome(&["play_after_the_source_was_removed"]);
}
