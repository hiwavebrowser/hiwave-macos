//! Value encoding tests (design section 3). Run by `cargo test -p sg-value`.
use sg_value::{Kind, Value};

const CANON_NAN: u64 = 0x7FF8_0000_0000_0000;
const ADDR_MAX: u64 = (1 << 48) - 1;

#[test]
fn a_value_is_eight_bytes_and_copy() {
    assert_eq!(std::mem::size_of::<Value>(), 8);
    let v = Value::int32(1);
    let w = v;
    assert_eq!(v, w);
}

#[test]
fn doubles_keep_every_bit_except_nan_payloads() {
    let samples = [
        0.0,
        -0.0,
        1.5,
        -1.5,
        f64::MAX,
        f64::MIN,
        f64::MIN_POSITIVE,
        5e-324,
        f64::INFINITY,
        f64::NEG_INFINITY,
        2147483648.0,
        -2147483649.0,
    ];
    for d in samples {
        let v = Value::from_f64(d);
        assert_eq!(v.kind(), Kind::Double, "{d}");
        assert_eq!(v.bits(), d.to_bits(), "{d}");
        assert_eq!(v.as_f64().map(f64::to_bits), Some(d.to_bits()), "{d}");
    }
}

#[test]
fn every_nan_becomes_the_one_canonical_nan() {
    let tagged = [
        Value::int32(7),
        Value::undefined(),
        Value::object(0x1234_5678),
        Value::string(ADDR_MAX),
        Value::hole(),
    ];
    let mut nans = vec![f64::NAN, -f64::NAN, f64::from_bits(0x7FF0_0000_0000_0001), f64::from_bits(u64::MAX)];
    nans.extend(tagged.iter().map(|v| f64::from_bits(v.bits())));
    for n in nans {
        let v = Value::from_f64(n);
        assert_eq!(v.kind(), Kind::Double, "{:#x}", n.to_bits());
        assert_eq!(v.bits(), CANON_NAN, "{:#x}", n.to_bits());
        assert!(v.as_f64().unwrap().is_nan());
    }
}

#[test]
fn no_double_bit_pattern_reads_as_a_tagged_kind() {
    let mut x = 0x9E37_79B9_7F4A_7C15u64;
    for _ in 0..200_000 {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        let v = Value::from_f64(f64::from_bits(x));
        assert_eq!(v.kind(), Kind::Double, "{x:#x}");
        assert!(!v.is_heap_pointer(), "{x:#x}");
        if !f64::from_bits(x).is_nan() {
            assert_eq!(v.bits(), x);
        }
    }
}

#[test]
fn int32_round_trips_and_is_not_a_double() {
    for i in [0, 1, -1, 42, i32::MAX, i32::MIN, 65536, -65536] {
        let v = Value::int32(i);
        assert_eq!(v.kind(), Kind::Int32, "{i}");
        assert_eq!(v.as_int32(), Some(i));
        assert_eq!(v.as_f64(), None);
        assert!(!v.is_heap_pointer());
    }
}

#[test]
fn an_overflowing_integer_becomes_a_double() {
    assert_eq!(Value::from_i64(i64::from(i32::MAX)).kind(), Kind::Int32);
    assert_eq!(Value::from_i64(i64::from(i32::MIN)).kind(), Kind::Int32);
    let over = Value::from_i64(i64::from(i32::MAX) + 1);
    assert_eq!(over.kind(), Kind::Double);
    assert_eq!(over.as_f64(), Some(2147483648.0));
    let under = Value::from_i64(i64::from(i32::MIN) - 1);
    assert_eq!(under.as_f64(), Some(-2147483649.0));
}

#[test]
#[allow(clippy::neg_multiply)]
fn negative_zero_is_always_a_double() {
    let nz = Value::number(-0.0);
    assert_eq!(nz.kind(), Kind::Double);
    assert!(nz.as_f64().unwrap().is_sign_negative());
    assert_eq!(nz.as_f64().unwrap(), 0.0);
    // the results an integer path must hand to the double path: 0 * -1 and 0 / -1
    assert_eq!(Value::number(0.0 * -1.0).kind(), Kind::Double);
    assert_eq!(Value::number(0.0 / -1.0).kind(), Kind::Double);
    assert_eq!(Value::number(0.0).kind(), Kind::Int32);
    assert_eq!(Value::number(0.0).as_int32(), Some(0));
    assert_ne!(Value::number(0.0), nz);
}

#[test]
fn number_picks_int32_only_for_exact_in_range_integers() {
    assert_eq!(Value::number(3.0).as_int32(), Some(3));
    assert_eq!(Value::number(-2147483648.0).as_int32(), Some(i32::MIN));
    assert_eq!(Value::number(2147483647.0).as_int32(), Some(i32::MAX));
    for d in [2147483648.0, -2147483649.0, 0.5, 1e300, f64::INFINITY, f64::NAN] {
        assert_eq!(Value::number(d).kind(), Kind::Double, "{d}");
    }
}

#[test]
fn immediates_have_their_own_kinds_and_values() {
    assert_eq!(Value::undefined().kind(), Kind::Undefined);
    assert_eq!(Value::null().kind(), Kind::Null);
    assert_eq!(Value::hole().kind(), Kind::Hole);
    assert_eq!(Value::bool(true).kind(), Kind::Bool);
    assert_eq!(Value::bool(true).as_bool(), Some(true));
    assert_eq!(Value::bool(false).as_bool(), Some(false));
    assert_eq!(Value::undefined().as_bool(), None);
    assert_ne!(Value::bool(true), Value::bool(false));
    for v in [Value::undefined(), Value::null(), Value::hole(), Value::bool(true), Value::int32(0)] {
        assert!(!v.is_heap_pointer());
    }
}

#[test]
fn heap_pointers_keep_a_48_bit_address_and_their_kind() {
    for addr in [0, 8, 0x1_0000_0000, 0x7FFF_FFFF_FFF8, ADDR_MAX] {
        let made = [
            (Value::string(addr), Kind::String),
            (Value::symbol(addr), Kind::Symbol),
            (Value::bigint(addr), Kind::BigInt),
            (Value::object(addr), Kind::Object),
        ];
        for (v, k) in made {
            assert_eq!(v.kind(), k, "{addr:#x}");
            assert_eq!(v.payload(), addr, "{addr:#x}");
            assert!(v.is_heap_pointer());
            assert_eq!(v.as_f64(), None);
            assert_eq!(v.as_int32(), None);
        }
    }
}

#[test]
#[should_panic(expected = "48 bits")]
fn an_address_above_48_bits_is_refused() {
    let _ = Value::object(1 << 48);
}

#[test]
fn all_tagged_kinds_have_distinct_bits() {
    let all = [
        Value::int32(0),
        Value::undefined(),
        Value::null(),
        Value::bool(false),
        Value::hole(),
        Value::string(0),
        Value::symbol(0),
        Value::bigint(0),
        Value::object(0),
        Value::from_f64(0.0),
        Value::from_f64(f64::NAN),
    ];
    for (i, a) in all.iter().enumerate() {
        for b in &all[i + 1..] {
            assert_ne!(a.bits(), b.bits());
        }
    }
}
