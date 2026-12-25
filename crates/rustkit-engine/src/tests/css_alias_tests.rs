//! Property aliases (`-webkit-transform`, `grid-gap`) and the 2009 flexbox (`display: -webkit-box`)
//! against Chrome 148's answers (tools/parity_oracle/css_alias_cases.json, css_cases_log.mjs).

use super::css_cases::check;

const CASES: &str = include_str!("../../../../tools/parity_oracle/css_alias_cases.json");

#[test]
fn an_alias_in_a_stylesheet_sets_the_real_property() {
    check(CASES, "sheet ");
    check(CASES, "keyframes");
}

#[test]
fn an_alias_in_an_inline_style_sets_the_real_property() {
    check(CASES, "inline ");
}

#[test]
fn the_cssom_and_supports_know_an_alias() {
    check(CASES, "rule style");
    check(CASES, "computed reads");
    check(CASES, "supports ");
}

#[test]
fn a_webkit_box_is_laid_out_by_its_own_properties() {
    check(CASES, "box ");
}
