//! Container query length units (css-contain-3 §8.1) in `parse_length`.
//!
//! With no query container for an axis a `cq*` unit is the small viewport
//! unit of that axis (§8.1: "the small viewport size"), so outside a build
//! that knows the containers (`set_cq_resolver`) each reads as its `v*`
//! counterpart, alone or in `calc()`. Before, every one of them dropped
//! its declaration.

use crate::{parse_length, CalcSum, Length};

#[test]
fn cq_units_without_a_container_are_viewport_units() {
    assert_eq!(parse_length("20cqw"), Some(Length::Vw(20.0)));
    assert_eq!(parse_length("20cqi"), Some(Length::Vw(20.0)));
    assert_eq!(parse_length("7.5cqh"), Some(Length::Vh(7.5)));
    assert_eq!(parse_length("7.5cqb"), Some(Length::Vh(7.5)));
    assert_eq!(parse_length("3cqmin"), Some(Length::Vmin(3.0)));
    assert_eq!(parse_length("3cqmax"), Some(Length::Vmax(3.0)));
    assert_eq!(parse_length("-2cqw"), Some(Length::Vw(-2.0)));
}

#[test]
fn cq_units_in_calc_without_a_container() {
    let want = Length::Calc(Box::new(CalcSum { px: -20.0, vw: 50.0, ..Default::default() }));
    assert_eq!(parse_length("calc(50cqw - 20px)"), Some(want));
    assert_eq!(parse_length("calc(100cqi / 5)"), Some(Length::Vw(20.0)));
    assert_eq!(parse_length("min(10cqh, 1000px)").is_some(), true);
}

#[test]
fn unknown_cq_like_units_still_fail() {
    assert_eq!(parse_length("1cq"), None);
    assert_eq!(parse_length("1cqx"), None);
    assert_eq!(parse_length("calc(1cqz + 1px)"), None);
}
