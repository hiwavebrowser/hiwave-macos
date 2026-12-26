//! The object model's value is a word of the interpreter as it stands. Run by `cargo test -p sg-vm`.

use sg_value::Value;
use sg_vm::{Kind, Word};

/// What the interpreter sees of a value, through the trait and nothing of the type's own.
fn seen<W: Word>(w: W) -> (Kind, Option<i32>, Option<f64>, Option<bool>) {
    (w.kind(), w.as_int32(), w.as_f64(), w.as_bool())
}

#[test]
fn a_value_of_the_object_model_is_a_word() {
    assert_eq!(seen(<Value as Word>::int32(-7)), (Kind::Int32, Some(-7), None, None));
    assert_eq!(seen(<Value as Word>::number(3.0)), (Kind::Int32, Some(3), None, None));
    assert_eq!(seen(<Value as Word>::from_f64(2.5)), (Kind::Double, None, Some(2.5), None));
    let negative_zero = <Value as Word>::number(-0.0);
    assert_eq!(seen(negative_zero).0, Kind::Double);
    assert!(negative_zero.as_f64().is_some_and(f64::is_sign_negative));
    assert_eq!(seen(<Value as Word>::bool(true)), (Kind::Bool, None, None, Some(true)));
    for (word, kind) in [
        (<Value as Word>::undefined(), Kind::Undefined),
        (<Value as Word>::null(), Kind::Null),
        (<Value as Word>::hole(), Kind::Hole),
    ] {
        assert_eq!(seen(word), (kind, None, None, None));
    }
    assert!(Word::is_nullish(<Value as Word>::null()) && !Word::is_object(<Value as Word>::null()));
    assert_ne!(Word::bits(<Value as Word>::undefined()), Word::bits(<Value as Word>::null()));
}
