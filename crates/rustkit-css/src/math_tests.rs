//! `math.rs`. Values marked Chrome are Chrome 148's computed values for the
//! same text; the rest follow css-values-4 §10 and are not measured.

use crate::math::{evaluate, Value};
use crate::{parse_calc_number, parse_length, parse_number_value, Length, MAX_LENGTH_PX};

fn px(value: &str) -> Option<f32> {
    parse_length(value).map(|l| l.to_px_with_viewport(10.0, 16.0, 200.0, 1280.0, 800.0))
}

fn near(got: Option<f32>, want: f32) -> bool {
    got.is_some_and(|got| (got - want).abs() <= 1e-3 * want.abs().max(1.0))
}

#[test]
fn lengths_as_in_chrome() {
    let wrong: Vec<_> = [
        ("round(23px,5px)", 25.0),
        ("round(up,23px,5px)", 25.0),
        ("mod(23px,5px)", 3.0),
        ("rem(23px,5px)", 3.0),
        ("calc(10px*sin(90deg))", 10.0),
        ("calc(10px*cos(0))", 10.0),
        ("calc(10px*tan(45deg))", 10.0),
        ("calc(10px*pow(2,3))", 80.0),
        ("calc(10px*sqrt(16))", 40.0),
        ("hypot(30px,40px)", 50.0),
        ("calc(10px*log(8,2))", 30.0),
        ("calc(10px*exp(0))", 10.0),
        ("abs(-20px)", 20.0),
        ("calc(10px*sign(5px))", 10.0),
        ("calc(1px*atan2(1,1)/1rad)", 0.785_398),
        ("calc(10px*pi)", 31.415_93),
        ("-webkit-calc(10px + 20px)", 30.0),
        ("calc(infinity*1px)", MAX_LENGTH_PX),
    ]
    .into_iter()
    .filter(|(value, want)| !near(px(value), *want))
    .map(|(value, want)| (value, px(value), want))
    .collect();
    assert!(wrong.is_empty(), "(value, got, want) {wrong:?}");
}

#[test]
fn numbers_and_angles_as_in_chrome() {
    for (value, want) in [("sin(30deg)", 0.5), ("max(1,5)", 5.0), ("round(4.4,1)", 4.0), ("round(1.23,.5)", 1.0), ("calc(1.25/.875)", 1.428_571)] {
        assert!(near(parse_number_value(value), want), "{value}: {:?}", parse_number_value(value));
    }
    for (value, want) in [("calc(45deg*2)", 90.0), ("atan2(1,1)", 45.0), ("calc(1turn/4)", 90.0)] {
        let Some(Value::Angle(got)) = evaluate(value) else { panic!("{value} is an angle") };
        assert!((got - want).abs() < 1e-9, "{value}: {got}");
    }
    for (value, want) in [("calc(1s/2)", 0.5), ("max(1s,200ms)", 1.0), ("calc(-1s*2)", -2.0)] {
        assert_eq!(evaluate(value), Some(Value::Time(want)), "{value}");
    }
}

/// A length is not a number, whichever comes first and wherever they meet.
#[test]
fn types_do_not_mix() {
    for value in [
        "calc(1px + 1)",
        "calc(1 + 1px)",
        "calc(0 + 1px)",
        "calc((1px + 0) * 2)",
        "max(0, 10px)",
        "clamp(0, 5vw, 10px)",
        "calc(1px + 1deg)",
        "calc(1deg + 1s)",
        "hypot(3px, 4)",
        "mod(5px, 2)",
        "round(20px, 3)",
        "round(20px)",
        "round(sideways, 20px, 3px)",
        "calc(5)",
        "calc(10px * 2px)",
        "calc(10 / 2px)",
        "sin(1px)",
        "pow(2px, 2)",
        "sqrt(4px)",
        "asin(1deg)",
        "calc(100% / 50%)",
        "junk(3px)",
        "calc(junk(3px) + 1px)",
        "max(1px, junk(2px))",
        "calc(1px 2px)",
        "calc(1px, 2px)",
        "calc(1px +2px)",
        "calc(1px+ 2px)",
        "calc(1px /* open",
        "(1px)",
        "calc(1px) 2px",
        "calc(- 1px)",
        "calc(-pi * 1px)",
        "abs()",
        "abs(1px, 2px)",
        "atan2(1)",
        "log(1, 2, 3)",
    ] {
        assert_eq!(parse_length(value), None, "{value}");
    }
}

#[test]
fn a_length_keeps_its_unit() {
    assert_eq!(parse_length("hypot(3em, 4em)"), Some(Length::Em(5.0)));
    assert_eq!(parse_length("abs(-2vw)"), Some(Length::Vw(2.0)));
    assert_eq!(parse_length("calc(2em * (3em / 1em))"), Some(Length::Em(6.0)));
    assert_eq!(parse_length("calc(10px / 2px * 1rem)"), Some(Length::Rem(5.0)));
    // A mix waits for its font size: 2em - 50px is -30px here.
    assert_eq!(px("abs(2em - 50px)"), Some(30.0));
    assert_eq!(px("calc(abs(2em - 50px) + 1px)"), Some(31.0));
    assert_eq!(parse_length("hypot(1em, 3px)"), None);
}

/// Every unit holds an infinity at the largest length, and a NaN is 0.
#[test]
fn nothing_infinite_reaches_layout() {
    for unit in ["px", "em", "rem", "vw", "vh", "vmin", "vmax", "%"] {
        for value in [format!("calc(infinity * 1{unit})"), format!("1e40{unit}"), format!("max(1px, infinity * 1{unit})")] {
            let got = px(&value).unwrap_or_else(|| panic!("{value} parses"));
            assert!(got.is_finite() && got >= MAX_LENGTH_PX / 100.0, "{value}: {got}");
        }
        assert_eq!(px(&format!("calc(nan * 1{unit})")), Some(0.0), "{unit}");
    }
    assert_eq!(px("calc(infinity * 0px)"), Some(0.0));
    assert_eq!(px("calc((1px + 1em) * infinity - (1px + 1em) * infinity)"), Some(0.0));
    // A term that is not there stays 0 under an infinite scale.
    assert_eq!(parse_length("calc((1px + 1em) * infinity + 5%)").and_then(|l| l.to_calc_sum()).map(|s| (s.percent, s.vw)), Some((5.0, 0.0)));
}

#[test]
fn stepping() {
    for (value, want) in [
        ("round(down, -7, 5)", -10.0),
        ("round(to-zero, -7, 5)", -5.0),
        ("round(up, -7, 5)", -5.0),
        ("round(-7.5, 5)", -5.0),
        ("round(7, -5)", 5.0),
        ("round(2.5)", 3.0),
        ("mod(-7, 5)", 3.0),
        ("mod(7, -5)", -3.0),
        ("rem(-7, 5)", -2.0),
        ("round(7, infinity)", 0.0),
        ("mod(7, infinity)", 7.0),
        ("rem(-7, infinity)", -7.0),
        ("mod(7, 0)", 0.0),
    ] {
        assert_eq!(parse_number_value(value), Some(want), "{value}");
    }
}

#[test]
fn trigonometry_is_exact_at_quarter_turns() {
    for (value, want) in [("cos(90deg)", 0.0), ("sin(180deg)", 0.0), ("sin(-90deg)", -1.0), ("cos(.5turn)", -1.0), ("tan(180deg)", 0.0)] {
        assert_eq!(parse_calc_number(value), Some(want), "{value}");
    }
    assert_eq!(parse_calc_number("tan(90deg)"), None);
}

#[test]
fn case_space_and_comments() {
    assert_eq!(parse_length("CALC(1PX + 2Px)"), Some(Length::Px(3.0)));
    assert_eq!(parse_length("10PX"), Some(Length::Px(10.0)));
    assert_eq!(parse_length("2Rem"), Some(Length::Rem(2.0)));
    assert_eq!(parse_length("AUTO"), Some(Length::Auto));
    assert_eq!(parse_length("calc( 1px\n+\t2px /* three */ )"), Some(Length::Px(3.0)));
    assert_eq!(parse_length("calc(6px/* by */*2)"), Some(Length::Px(12.0)));
    assert_eq!(parse_length("calc(1e1px + 1em * 0)"), Some(Length::Px(10.0)));
}

/// As long as its author makes it: no recursion per term or factor.
#[test]
fn a_long_sum_or_product_is_read() {
    let sum = format!("calc(0px{})", " + 1px".repeat(100_000));
    assert_eq!(parse_length(&sum), Some(Length::Px(100_000.0)));
    let product = format!("calc(1px{})", " * 1px / 1px".repeat(50_000));
    assert_eq!(parse_length(&product), Some(Length::Px(1.0)));
    let deep = |n: usize| format!("{}1px{}", "calc(".repeat(n), ")".repeat(n));
    assert_eq!(parse_length(&deep(100)), Some(Length::Px(1.0)));
    assert_eq!(parse_length(&deep(101)), None);
}

/// Out of a property's range, a written number is invalid and a math function
/// is the nearest value in it.
#[test]
fn a_range_refuses_what_is_written_and_clamps_what_is_worked_out() {
    use crate::{parse_integer_value, parse_number_from};
    assert_eq!(parse_number_from("-1", 0.0), None);
    assert_eq!(parse_number_from("calc(-1)", 0.0), Some(0.0));
    assert_eq!(parse_number_from("calc(1px)", 0.0), None);
    assert_eq!(parse_integer_value("calc(2.5)"), Some(3));
    assert_eq!(parse_integer_value("calc(-2.5)"), Some(-2));
    assert_eq!(parse_integer_value("2.5"), None);
    assert_eq!(parse_integer_value("calc(infinity)"), Some(i32::MAX));
}

/// Dividing is one rounding, not a multiplication by a rounded third: a grid of
/// three columns must not come out a hair wider than its container.
#[test]
fn a_third_is_divided_once() {
    for n in [3.0f32, 6.0, 7.0, 9.0, 11.0, 13.0] {
        assert_eq!(parse_length(&format!("calc(100% / {n})")), Some(Length::Percent(100.0 / n)), "{n}");
        let mixed = parse_length(&format!("calc((100% - 20px) / {n})")).and_then(|l| l.to_calc_sum()).expect("a sum");
        assert_eq!((mixed.percent, mixed.px), (100.0 / n, -20.0 / n), "{n}");
    }
}
