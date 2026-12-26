//! The object store when memory runs out: what failed is not there, and nothing that was there is lost.
//! Run with `cargo test -p sg-object`.

use sg_heap::{Config, Heap, Local, Scope};
use sg_object::{object, Attributes, PropertyKey, Root, ShapeTable};
use sg_value::Value;

const ROOT: Root = Root { proto: None, class: 0, inline_slots: 4 };
const DATA: Attributes = Attributes::DATA;

/// A heap in which only the store's own arrays can run out: the values are immediates.
fn small() -> Heap<Value> {
    Heap::new(Config { nursery_bytes: 4096, max_old_bytes: 1 << 20, first_old_collection_bytes: 16 << 10, ..Config::default() })
}

/// Every key has the number of its place, and the object lists as many keys as there are.
fn check(scope: &Scope<Value>, shapes: &ShapeTable, object: Local, keys: &[PropertyKey], what: &str) {
    for (n, &key) in keys.iter().enumerate() {
        let own = object::get(scope, shapes, object, key).unwrap_or_else(|| panic!("{what}: key {n} of {} gone", keys.len()));
        assert_eq!(own.value.as_int32(), Some(n as i32), "{what}: key {n}");
    }
    let mut listed = Vec::new();
    object::own_keys(scope, shapes, object, &mut listed);
    assert_eq!(listed.len(), keys.len(), "{what}: own_keys");
}

/// Defines keys until fifty definitions have failed.
fn fill(make: impl Fn(u32) -> PropertyKey, attributes: Attributes, what: &str) {
    let heap = small();
    let scope = heap.scope();
    let mut shapes = ShapeTable::new();
    let root = shapes.root(ROOT);
    let object = object::new(&scope, root, &shapes, 0).unwrap();
    let mut keys = Vec::new();
    let mut failures = 0;
    for i in 0..200_000u32 {
        let inner = scope.child();
        let value = inner.immediate(Value::int32(keys.len() as i32));
        let key = make(i);
        match object::define_data(&inner, &mut shapes, object, key, attributes, value) {
            Ok(()) => keys.push(key),
            Err(_) => {
                failures += 1;
                assert!(object::get(&inner, &shapes, object, key).is_none(), "{what}: a key that failed is there");
                check(&inner, &shapes, object, &keys, what);
                if failures == 50 {
                    break;
                }
            }
        }
    }
    assert_eq!(failures, 50, "{what}: memory never ran out");
    heap.collect();
    check(&scope, &shapes, object, &keys, what);
}

#[test]
fn named_keys_until_memory_runs_out() {
    fill(PropertyKey::string, DATA, "named");
}

#[test]
fn elements_until_memory_runs_out() {
    fill(|i| PropertyKey::index(i).unwrap(), DATA, "elements");
}

#[test]
fn far_indices_until_memory_runs_out() {
    fill(|i| PropertyKey::index(i * 5000 + 5000).unwrap(), DATA, "far indices");
}

#[test]
fn indices_with_other_attributes_until_memory_runs_out() {
    fill(|i| PropertyKey::index(i).unwrap(), DATA.without(Attributes::ENUMERABLE), "hidden indices");
}

/// As freezing does: every element redefined with other attributes in a heap that is nearly full. Each stays an
/// element or is in the shape, with its value, whether its move succeeded or not.
#[test]
fn elements_redefined_while_memory_is_short() {
    let heap = small();
    let scope = heap.scope();
    let mut shapes = ShapeTable::new();
    let root = shapes.root(ROOT);
    let object = object::new(&scope, root, &shapes, 0).unwrap();
    let mut count = 0u32;
    loop {
        let inner = scope.child();
        let value = inner.immediate(Value::int32(count as i32));
        if object::define_data(&inner, &mut shapes, object, PropertyKey::index(count).unwrap(), DATA, value).is_err() {
            break;
        }
        count += 1;
    }
    for i in 0..count {
        let inner = scope.child();
        let key = PropertyKey::index(i).unwrap();
        let held = inner.immediate(object::get(&inner, &shapes, object, key).unwrap().value);
        let _ = object::define_data(&inner, &mut shapes, object, key, Attributes::ENUMERABLE, held);
        let own = object::get(&inner, &shapes, object, key).expect("still there");
        assert_eq!(own.value.as_int32(), Some(i as i32));
    }
    let mut listed = Vec::new();
    object::own_keys(&scope, &shapes, object, &mut listed);
    assert_eq!(listed.len() as u32, count);
}
