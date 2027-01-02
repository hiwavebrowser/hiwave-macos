//! Transitions of lengths and sizes (owner's hand test 2026-11-17, group
//! C): `line-height`, the four `border-*-radius` corners and
//! `background-size` jumped to their end value, and a length between two
//! units (`10px` to `50%`, `1rem` to `50%`, which Tailwind writes) started
//! no transition at all. Two units now interpolate as a `calc()` mix.
//!
//! Oracle: Chrome for Testing 148.0.7778.216 through
//! `tools/parity_oracle/css_transitions_sizes_log.mjs`, receipt
//! `docs/diagnostics/2026-11-17/css_transitions_sizes_cft148.json`: the
//! value at currentTime 50 of a 100 ms linear transition, the transitions
//! that start, and the events once finished.
//!
//! Sampling is on the page's virtual clock: `.on` lands and a style read
//! in the same script starts the transition at the clock as it stands,
//! then `pump_live` moves the clock exactly 50 ms.

use crate::animation_test_support::{check, check_discrete};

const CORNERS: [&str; 4] = [
    "border-top-left-radius",
    "border-top-right-radius",
    "border-bottom-right-radius",
    "border-bottom-left-radius",
];

// ---------------------------------------------------- two units: calc()

#[test]
fn a_length_between_two_units_interpolates_as_calc() {
    check(
        "#h{width:100px}#h.on{width:50%}",
        "width",
        &["width"],
        "250px",
        "400px",
    );
    check(
        "#h{padding-left:10px}#h.on{padding-left:10%}",
        "padding-left",
        &["padding-left"],
        "45px",
        "80px",
    );
}

/// The case group B pinned as a jump: px or rem against % now runs.
#[test]
fn a_translate_between_two_units_interpolates_as_calc() {
    let translate = ["translate"];
    check(
        "#h{translate:10px}#h.on{translate:50%}",
        "translate",
        &translate,
        "calc(25% + 5px)",
        "50%",
    );
    check(
        "#h{translate:1rem}#h.on{translate:50%}",
        "translate",
        &translate,
        "calc(25% + 8px)",
        "50%",
    );
}

// ---------------------------------------------------------- line-height

#[test]
fn line_height_interpolates_lengths_and_numbers() {
    let lh = ["line-height"];
    check(
        "#h{line-height:20px}#h.on{line-height:40px}",
        "line-height",
        &lh,
        "30px",
        "40px",
    );
    check(
        "#h{line-height:1}#h.on{line-height:2}",
        "line-height",
        &lh,
        "24px",
        "32px",
    );
    check(
        "#h{line-height:100%}#h.on{line-height:200%}",
        "line-height",
        &lh,
        "24px",
        "32px",
    );
}

/// A percentage and an `em` are lengths: they mix with each other and with
/// pixels, and not with a number. Midpoints read off Chromium 143.
#[test]
fn line_height_in_font_units_interpolates_as_a_length() {
    let lh = ["line-height"];
    for (css, mid, end) in [
        ("#h{line-height:1em}#h.on{line-height:2em}", "24px", "32px"),
        ("#h{line-height:100%}#h.on{line-height:40px}", "28px", "40px"),
    ] {
        check(css, "line-height", &lh, mid, end);
    }
    check_discrete("#h{line-height:100%}#h.on{line-height:2}", "line-height", "32px");
}

#[test]
fn line_height_normal_and_a_number_against_a_length_are_discrete() {
    check_discrete(
        "#h{line-height:1}#h.on{line-height:40px}",
        "line-height",
        "40px",
    );
    check_discrete(
        "#h{line-height:normal}#h.on{line-height:40px}",
        "line-height",
        "40px",
    );
}

// -------------------------------------------------------- border-radius

#[test]
fn border_radius_interpolates_every_corner() {
    check(
        "#h{border-radius:0px}#h.on{border-radius:20px}",
        "border-top-left-radius",
        &CORNERS,
        "10px",
        "20px",
    );
    check(
        "#h{border-radius:0px}#h.on{border-radius:10px 20px 30px 40px}",
        "border-radius",
        &CORNERS,
        "5px 10px 15px 20px",
        "10px 20px 30px 40px",
    );
}

#[test]
fn border_radius_interpolates_both_radii_and_percentages() {
    check(
        "#h{border-radius:10px / 20px}#h.on{border-radius:30px / 40px}",
        "border-top-left-radius",
        &CORNERS,
        "20px 30px",
        "30px 40px",
    );
    // Chrome 148 writes these as `25%` / `calc(25% + 5px)` / `50%`: a
    // percentage radius stays a percentage in getComputedStyle
    // (`radius_computed`, border-radius computed values).
    check(
        "#h{border-radius:0%}#h.on{border-radius:50%}",
        "border-top-left-radius",
        &CORNERS,
        "25%",
        "50%",
    );
    check(
        "#h{border-radius:10px}#h.on{border-radius:50%}",
        "border-top-left-radius",
        &CORNERS,
        "calc(25% + 5px)",
        "50%",
    );
}

#[test]
fn one_named_corner_transitions_alone() {
    check(
        "#h{border-top-right-radius:0px;transition:border-top-right-radius 100ms linear}\
         #h.on{border-top-right-radius:20px}",
        "border-top-right-radius",
        &["border-top-right-radius"],
        "10px",
        "20px",
    );
}

// ------------------------------------------------------ background-size

#[test]
fn background_size_interpolates_each_dimension() {
    let bs = ["background-size"];
    check(
        "#h{background-size:10px 20px}#h.on{background-size:30px 40px}",
        "background-size",
        &bs,
        "20px 30px",
        "30px 40px",
    );
    check(
        "#h{background-size:0% 0%}#h.on{background-size:100% 50%}",
        "background-size",
        &bs,
        "50% 25%",
        "100% 50%",
    );
    check(
        "#h{background-size:10px auto}#h.on{background-size:30px auto}",
        "background-size",
        &bs,
        "20px",
        "30px",
    );
}

#[test]
fn background_size_interpolates_per_layer() {
    check(
        "#h{background:linear-gradient(red,blue) no-repeat,linear-gradient(green,blue) no-repeat;\
         background-size:10px 10px,20px 20px}#h.on{background-size:30px 30px,40px 40px}",
        "background-size",
        &["background-size"],
        "20px 20px, 30px 30px",
        "30px 30px, 40px 40px",
    );
}

#[test]
fn background_size_keywords_are_discrete() {
    check_discrete(
        "#h{background-size:auto}#h.on{background-size:30px 40px}",
        "background-size",
        "30px 40px",
    );
    check_discrete(
        "#h{background-size:cover}#h.on{background-size:30px 40px}",
        "background-size",
        "30px 40px",
    );
}
