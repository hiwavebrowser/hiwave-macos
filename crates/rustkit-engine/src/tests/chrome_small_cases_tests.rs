//! `overflow: clip` in block layout, `aspect-ratio` from the `width` and `height` attributes, and the
//! attributes whose value a selector matches without regard to case, against Chrome 148's answers
//! (tools/parity_oracle/*_cases.json, css_cases_log.mjs).

use super::css_cases::check;

const CLIP: &str = include_str!("../../../../tools/parity_oracle/overflow_clip_cases.json");
const RATIO: &str = include_str!("../../../../tools/parity_oracle/ratio_hint_cases.json");
const CASE: &str = include_str!("../../../../tools/parity_oracle/attribute_case_cases.json");
const MEDIA: &str = include_str!("../../../../tools/parity_oracle/media_space_cases.json");
const SPACES: &str = include_str!("../../../../tools/parity_oracle/value_space_cases.json");
#[cfg(target_os = "macos")]
const PSEUDO: &str = include_str!("../../../../tools/parity_oracle/pseudo_line_cases.json");
const WHOLE: &str = include_str!("../../../../tools/parity_oracle/css_calc_integer_cases.json");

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

/// Numbers and whole numbers written as `calc()`, and those past the range.
#[test]
fn a_number_may_be_written_as_calc() {
    check(WHOLE, "");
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

/// Minified values: nothing stands between `)`, `]` or a string and the token after it.
#[test]
fn a_value_is_read_without_the_spaces_it_may_leave_out() {
    check(SPACES, "");
}

/// The three under `gaps` in the file are not judged: a sheet applies a query whose grammar is broken by a second kind of
/// connector (`(a) and (b) or (c)`), with and without the spaces, where `matchMedia()` refuses it as Chrome does.
#[test]
fn a_media_query_needs_no_space_behind_a_bracket() {
    check(MEDIA, "");
}

/// How tall a line is with a pseudo-element's box and its text in it. On macOS, where the recorded font is.
#[test]
#[cfg(target_os = "macos")]
fn a_pseudo_elements_text_does_not_make_its_line_taller() {
    check(PSEUDO, "");
}
