//! `Heap::lend_units`: a data object's words read in place, and nothing that could move or change them meanwhile.
//! Run with `cargo test -p sg-heap --test lend`; Miri: `cargo +nightly miri test -p sg-heap --test lend`.

mod common;

use common::{int, W};
use sg_heap::{Config, Heap, Scope, STRING};
use std::panic::{catch_unwind, AssertUnwindSafe};

fn heap() -> Heap<W> {
    Heap::new(Config { nursery_bytes: 4096, stress: 1, ..Config::default() })
}

/// A data object of `words` words whose first word after the length holds the units 1, 2, 3, 4, and so on.
fn text(scope: &Scope<W>, units: u16) -> W {
    let object = scope.alloc_data(STRING, 1 + u32::from(units).div_ceil(4)).unwrap();
    scope.set_data(object, 0, u64::from(units));
    for word in 0..units.div_ceil(4) {
        let four = (0..4).map(|i| u64::from((word * 4 + i + 1).min(units)) << (16 * i)).fold(0, |a, b| a | b);
        scope.set_data(object, 1 + u32::from(word), four);
    }
    scope.get(object)
}

#[test]
fn the_units_are_read_in_place_and_in_order() {
    let heap = heap();
    let scope = heap.scope();
    let string = text(&scope, 6);
    let read = heap.lend_units(string, 1, 6, <[u16]>::to_vec);
    assert_eq!(read, Some(vec![1, 2, 3, 4, 5, 6]));
    assert_eq!(heap.lend_units(string, 1, 0, <[u16]>::len), Some(0));
    // Two strings at once, and the same one twice.
    let both = heap.lend_units(string, 1, 6, |a| heap.lend_units(string, 1, 2, |b| (a[5], b[1])));
    assert_eq!(both, Some(Some((6, 2))));
}

#[test]
fn what_is_not_inside_a_data_object_is_not_lent() {
    let heap = heap();
    let scope = heap.scope();
    let string = text(&scope, 4);
    assert_eq!(heap.lend_units(string, 1, 5, <[u16]>::len), None, "past the end");
    assert_eq!(heap.lend_units(string, 3, 0, <[u16]>::len), None, "starts past the end");
    assert_eq!(heap.lend_units(string, u32::MAX, u32::MAX, <[u16]>::len), None, "no overflow");
    assert_eq!(heap.lend_units(int(8), 0, 0, <[u16]>::len), None, "not an object");
    let slots = scope.alloc(9, 2).unwrap();
    assert_eq!(heap.lend_units(scope.get(slots), 0, 1, <[u16]>::len), None, "an object of values");
    // The allocation above moved the string, in stress mode: the old value is refused.
    assert_eq!(heap.lend_units(string, 1, 4, <[u16]>::len), None, "stale");
}

#[test]
fn nothing_moves_or_changes_what_is_lent() {
    let heap = heap();
    let scope = heap.scope();
    let string = text(&scope, 4);
    let handle = scope.checked(string).unwrap();
    let refused = |what: &str, run: &dyn Fn()| {
        let lent = heap.lend_units(string, 1, 4, |units| {
            let error = catch_unwind(AssertUnwindSafe(run)).expect_err(what);
            let text = error.downcast_ref::<String>().map(String::as_str);
            let message = text.or_else(|| error.downcast_ref::<&str>().copied()).unwrap_or_default();
            assert!(message.contains("lent"), "{what}: {message}");
            units.to_vec()
        });
        assert_eq!(lent, Some(vec![1, 2, 3, 4]), "{what}");
    };
    refused("allocate", &|| assert!(scope.alloc(9, 1).is_ok()));
    refused("collect", &|| heap.collect());
    refused("scavenge", &|| heap.scavenge());
    refused("write", &|| scope.set_data(handle, 1, 0));
    // Given back, the heap is as usable as before, after a panic too.
    let gave_up = catch_unwind(AssertUnwindSafe(|| heap.lend_units(string, 1, 4, |_| panic!("a reader's own"))));
    assert!(gave_up.is_err());
    scope.set_data(handle, 1, 9);
    heap.collect();
    assert_eq!(scope.data(handle, 1), 9);
}
