//! `overflow: clip` in block layout, `aspect-ratio` from the `width` and `height` attributes, and the
//! attributes whose value a selector matches without regard to case, and the width of an image under a
//! `max-height`, against Chrome 148's answers (tools/parity_oracle/*_cases.json,
//! css_cases_log.mjs).

use super::css_cases::check;

const CLIP: &str = include_str!("../../../../tools/parity_oracle/overflow_clip_cases.json");
const RATIO: &str = include_str!("../../../../tools/parity_oracle/ratio_hint_cases.json");
const CASE: &str = include_str!("../../../../tools/parity_oracle/attribute_case_cases.json");
const MAX_HEIGHT: &str = include_str!("../../../../tools/parity_oracle/image_max_height_cases.json");

#[test]
fn margins_collapse_through_a_box_that_clips() {
    check(CLIP, "margins ");
}

#[test]
fn a_box_that_clips_shares_its_floats() {
    check(CLIP, "a float ");
}

#[test]
fn an_inline_block_that_clips_keeps_its_baseline() {
    check(CLIP, "the baseline ");
}

#[test]
fn a_dimension_attribute_with_a_unit_gives_a_ratio() {
    check(RATIO, "");
}

#[test]
fn some_attributes_match_without_regard_to_case() {
    check(CASE, "names ");
    check(CASE, "a rule");
    check(CASE, "an ");
}

#[test]
fn a_query_matches_some_attributes_without_regard_to_case() {
    check(CASE, "queries");
    check(CASE, "closest ");
}

#[test]
fn a_max_height_narrows_an_image_of_auto_width_only() {
    check(MAX_HEIGHT, "");
}
