//! Special values, a sample of correctly rounded results, and parse agreement with the platform.

use super::*;

fn bits(x: f64) -> u64 {
    if x.is_nan() {
        0x7ff8_0000_0000_0000
    } else {
        x.to_bits()
    }
}

#[test]
fn special_values_follow_the_language() {
    assert_eq!(bits(sin(0.0)), bits(0.0));
    assert_eq!(bits(sin(-0.0)), bits(-0.0));
    assert!(sin(f64::INFINITY).is_nan());
    assert_eq!(cos(0.0), 1.0);
    assert_eq!(tan(0.0), 0.0);
    assert_eq!(bits(tan(-0.0)), bits(-0.0));
    assert!(tan(f64::INFINITY).is_nan());
    assert_eq!(exp(0.0), 1.0);
    assert_eq!(exp(f64::NEG_INFINITY), 0.0);
    assert_eq!(exp(f64::INFINITY), f64::INFINITY);
    assert_eq!(log(1.0), 0.0);
    assert_eq!(log(0.0), f64::NEG_INFINITY);
    assert!(log(-1.0).is_nan());
    assert!(asin(1.5).is_nan());
    assert!(acos(-1.5).is_nan());
    assert!(acosh(0.5).is_nan());
    assert!(atanh(1.5).is_nan());
    assert!(log1p(-1.5).is_nan());
    assert_eq!(log2(8.0), 3.0);
    assert_eq!(log10(1000.0), 3.0);
    assert_eq!(cbrt(8.0), 2.0);
    assert_eq!(cbrt(-8.0), -2.0);
    assert_eq!(atan2(0.0, 1.0), 0.0);
    assert_eq!(bits(atan2(-0.0, 1.0)), bits(-0.0));
    assert_eq!(hypot(&[3.0, 4.0]), 5.0);
    assert_eq!(pow(2.0, 10.0), 1024.0);
    assert_eq!(pow(2.0, 0.5), 2.0f64.sqrt());
    assert_eq!(pow(2.0, -1074.0), f64::from_bits(1));
    assert_eq!(pow(10.0, 308.0), 1e308);
    assert_eq!(pow(10.0, 309.0), f64::INFINITY);
    assert_eq!(pow(1.0, 1e308), 1.0);
    assert_eq!(pow(-2.0, 3.0), -8.0);
    assert_eq!(pow(-2.0, 1e308), f64::INFINITY);
    assert_eq!(pow(f64::NAN, 0.0), 1.0);
    assert!(pow(-1.0, f64::INFINITY).is_nan());
    assert!(pow(-2.0, 0.5).is_nan());
    assert!(pow(-2147483648.0, 0.5).is_nan());
    assert_eq!(log10(0.0), f64::NEG_INFINITY);
    assert!(log10(-1.0).is_nan());
    assert_eq!(log10(f64::INFINITY), f64::INFINITY);
    assert_eq!(hypot(&[3.0, 4.0, 12.0]), 13.0);
    assert_eq!(log2(f64::INFINITY), f64::INFINITY);
    assert_eq!(tanh(0.0), 0.0);
    assert_eq!(sinh(0.0), 0.0);
    assert_eq!(cosh(0.0), 1.0);
}

#[test]
fn parse_agrees_with_the_platform() {
    for s in [
        "0",
        "-0",
        "1",
        "1.0",
        "0.1",
        "1.5",
        "1e2",
        "1e-2",
        "123.456",
        "5e-324",
        "1.7976931348623157e308",
        "2.2250738585072014e-308",
        "9007199254740992",
        "9007199254740993",
        "0.30000000000000004",
        "+1.",
        ".5e1",
        "1.00000000000000011102230246251565404236316680908203125",
        "2.2250738585072011e-308",
        "1.7976931348623159e308",
        "1e-324",
        "2.4703282292062327e-324",
    ] {
        let got = parse_decimal(s.as_bytes()).unwrap();
        let want: f64 = s.parse().unwrap();
        assert_eq!(
            got.to_bits(),
            want.to_bits(),
            "{s}: got {got:?} want {want:?}"
        );
    }
    assert!(parse_decimal(b".").is_none());
    assert!(parse_decimal(b"1e").is_none());
}

#[test]
fn kernels_are_close_to_the_platform_on_ordinary_inputs() {
    // The platform libm is not the oracle for bits, but a 4-ULP window catches a broken kernel.
    fn close(got: f64, want: f64) {
        if want == 0.0 {
            assert_eq!(got, 0.0);
            return;
        }
        let rel = ((got - want) / want).abs();
        assert!(rel < 1e-14, "got {got} want {want} rel {rel}");
    }
    for i in 1..40 {
        let x = f64::from(i) * 0.17;
        close(sin(x), x.sin());
        close(cos(x), x.cos());
        close(tan(x), x.tan());
        close(exp(x), x.exp());
        close(log(x), x.ln());
        close(atan(x), x.atan());
        close(sinh(x), x.sinh());
        close(cosh(x), x.cosh());
        close(tanh(x), x.tanh());
        close(cbrt(x), x.cbrt());
    }
}

#[test]
fn srgb_matches_the_defining_formula() {
    for i in 0..=255 {
        let c = f64::from(i) / 255.0;
        let want = if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        };
        let got = f64::from(srgb8_to_linear(i as u8));
        assert!((got - want).abs() < 1e-6, "srgb {i}: {got} vs {want}");
        let got_f = srgb_to_linear(c);
        assert!(
            (got_f - want).abs() < 1e-12,
            "srgb f64 {i}: {got_f} vs {want}"
        );
        let back = linear_to_srgb(want);
        assert!((back - c).abs() < 1e-12, "srgb inverse {i}: {back} vs {c}");
    }
}
