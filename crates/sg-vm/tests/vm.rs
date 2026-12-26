//! The interpreter alone, over assembled code: what a program cannot show. Run by `cargo test -p sg-vm`.
use sg_bytecode::{assemble, compile, Function};
use sg_vm::model::{Model, Value};
use sg_vm::{number_to_string, string_to_number, to_int32, Halt, Seen, Store, Vm, Word, FUEL};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

fn vm(stress: u32) -> Vm<Model> {
    Vm::new(Model::new(1 << 12, stress)).unwrap()
}

fn run_text(text: &str, nested: Vec<Function>) -> Result<Value, Halt> {
    let mut f = assemble(text).expect("assembles");
    f.functions = nested.into_iter().map(Rc::new).collect();
    let vm = vm(1);
    let program = vm.load(&Rc::new(f)).expect("verifies");
    vm.run(program)
}

#[test]
fn a_new_frame_starts_as_undefined_whatever_ran_there_before() {
    let leave = assemble("function leave near 8\n0: LoadInt r7, 7\n1: LoadInt r5, 5\n2: Return r7").unwrap();
    let look = assemble("function look params 1 near 8\n0: Return r7").unwrap();
    let look_far = assemble("function far near 4 far 4\n0: LoadFar r3, far1\n1: Return r3").unwrap();
    for (f, after) in [("f1", "look"), ("f2", "far")] {
        let main = format!(
            "function main near 6 feedback 1\n0: Closure r2, f0, r0\n1: Call r5, r2, 0, fb0\n2: Closure r2, {f}, r0\n3: Call r5, r2, 0, fb0\n4: Return r5"
        );
        let got = run_text(&main, vec![leave.clone(), look.clone(), look_far.clone()]);
        assert_eq!(got, Ok(Value::undefined()), "{after}");
    }
}

#[test]
fn registers_above_a_call_window_stay_valid_across_a_collection_in_the_callee() {
    // `r5` lies above the window at `r2` and above the callee's whole frame.
    let callee = assemble("function f near 3\n0: NewEnv r2, r0, 1\n1: NewEnv r2, r0, 1\n2: ReturnUndefined").unwrap();
    let main = "function main near 8 feedback 1\n0: LoadConst r5, k0\n1: ToStr r5, r5\n2: AddInt r5, r5, 1, fb0\n3: Closure r2, f0, r0\n4: Call r2, r2, 0, fb0\n5: AddInt r6, r5, 2, fb0\n6: Throw r6\nk0: \"s\"";
    let mut f = assemble(main).unwrap();
    f.functions = vec![Rc::new(callee)];
    let vm = vm(1);
    let program = vm.load(&Rc::new(f)).unwrap();
    assert_eq!(vm.run(program), Err(Halt::Throw));
    let thrown = vm.store.take_pending();
    assert_eq!(vm.store.with_string(thrown, String::from_utf16_lossy), "s12");
}

fn start(source: &str, stress: u32) -> (Vm<Model>, u32) {
    let vm = vm(stress);
    let program = vm.load(&compile(source, 1 << 20).expect("compiles")).expect("the compiler's code verifies");
    (vm, program)
}

/// A conversion calls `valueOf` with no `Call` instruction and no loop. Work done only that way must still come to
/// the interrupt word: here each call makes two more, 20,000 in all, and none of them runs a back-edge.
#[test]
fn work_done_only_through_conversions_stops_at_the_interrupt_word() {
    let source = "var n = 0; var o = {valueOf: function() { n = n + 1; if (n > 20000) return 0; try { +o; } catch (e) {} try { +o; } catch (e) {} return 0; }}; +o; print(n);";
    let (vm, program) = start(source, 0);
    assert!(vm.run(program).is_ok(), "with no interrupt it ends");
    let calls: u64 = vm.output()[0].parse().expect("a count");
    assert!(calls > 20000 && u64::from(FUEL) < 20000, "and makes more calls than one budget holds: {calls}");
    let (mut vm, program) = start(source, 0);
    vm.set_interrupt(Arc::new(AtomicU64::new(7)), 7);
    assert_eq!(vm.run(program), Err(Halt::Interrupted));
    assert!(vm.output().is_empty());
}

#[test]
fn an_endless_loop_and_endless_calls_stop_at_the_interrupt_word_and_nothing_catches_it() {
    for source in [
        "for (;;) {}",
        "while (true) { try { while (true) {} } catch (e) { print('caught'); } }",
        "function f() {} for (;;) f();",
        "do { if (1) continue; } while (1);",
        "for (;;) { try { throw 1; } catch (e) {} }",
    ] {
        for value in [7, u64::MAX] {
            let (mut vm, program) = start(source, 0);
            vm.set_interrupt(Arc::new(AtomicU64::new(value)), 7);
            assert_eq!(vm.run(program), Err(Halt::Interrupted), "{source}");
            assert_eq!(vm.counts().units, u64::from(FUEL), "stopped at the first look");
            assert!(vm.output().is_empty());
        }
    }
    let (mut vm, program) = start("for (var i = 0; i < 10000; i++) {} print(i);", 0);
    let word = Arc::new(AtomicU64::new(6));
    vm.set_interrupt(word.clone(), 7);
    assert!(vm.run(program).is_ok(), "another turn's stop is not this one's");
    word.store(0, Ordering::Relaxed);
    assert_eq!(vm.output(), ["10000"]);
}

#[test]
fn units_count_back_edges_and_calls() {
    let (vm, program) = start("function f() {} for (var i = 0; i < 5000; i++) f();", 0);
    vm.run_counting(program).unwrap();
    assert_eq!((vm.counts().units, vm.counts().calls), (10_000, 5000));
    let loops = sg_bytecode::Op::NAMES.iter().position(|n| *n == "Loop").unwrap();
    assert_eq!(vm.counts().ops[loops], 5000);
}

#[test]
fn recursion_without_end_is_a_range_error_the_program_can_catch() {
    let (vm, program) = start("function f() { return f(); } try { f(); } catch (e) { print(typeof e); } f();", 1);
    assert_eq!(vm.run(program), Err(Halt::Throw));
    assert_eq!(vm.output(), ["object"]);
    assert_eq!(vm.thrown_name().as_deref(), Some("RangeError"));
}

#[test]
fn feedback_records_what_is_not_int32() {
    let seen = |args: &str| {
        let (vm, program) = start(&format!("function f(a, b) {{ return a * b; }} f({args});"), 0);
        vm.run(program).unwrap();
        vm.seen("f", 0).unwrap()
    };
    assert_eq!(seen("2, 3"), Seen(0));
    assert_eq!(seen("65536, 65536"), Seen(Seen::DOUBLE), "an int32 overflow");
    assert_eq!(seen("0, -1"), Seen(Seen::DOUBLE), "a negative zero");
    assert_eq!(seen("1.5, 2"), Seen(Seen::DOUBLE));
    assert_eq!(seen("'2', 1.5"), Seen(Seen::DOUBLE | Seen::STRING));
    assert_eq!(seen("null, 1"), Seen(Seen::OTHER));
}

#[test]
fn garbage_is_collected_and_live_strings_are_not() {
    let (vm, program) = start("var s = 'x'; for (var i = 0; i < 300000; i++) { s = 'a' + i; } print(s);", 0);
    vm.run(program).unwrap();
    assert_eq!(vm.output(), ["a299999"]);
    assert!(vm.store.allocations() > 300_000 && vm.store.collections() > 2);
    assert!(vm.store.live() < 100_000, "{} live", vm.store.live());
}

#[test]
#[should_panic(expected = "a stale value")]
fn the_model_heap_catches_a_value_kept_across_a_collection() {
    let store = Model::new(4, 1);
    let old = store.new_string(&[97]).unwrap();
    store.new_string(&[98]).unwrap();
    store.with_string(old, <[u16]>::len);
}

#[test]
fn numbers_print_and_read_as_the_language_says() {
    let cases = [
        (0.0, "0"), (-0.0, "0"), (1.0, "1"), (-1.5, "-1.5"), (1e20, "100000000000000000000"), (1e21, "1e+21"), (1.25e21, "1.25e+21"),
        (1e-6, "0.000001"), (1e-7, "1e-7"), (1.5e-7, "1.5e-7"), (123.456, "123.456"), (5e-324, "5e-324"), (0.1 + 0.2, "0.30000000000000004"),
        (f64::NAN, "NaN"), (f64::NEG_INFINITY, "-Infinity"), (4294967296.0, "4294967296"),
    ];
    for (d, s) in cases {
        assert_eq!(number_to_string(d), s);
    }
    let read = |s: &str| string_to_number(&s.encode_utf16().collect::<Vec<_>>());
    for (s, d) in [("", 0.0), (" \n", 0.0), ("0x1F", 31.0), ("0B11", 3.0), ("0o17", 15.0), ("+1.", 1.0), (".5e1", 5.0), ("-Infinity", f64::NEG_INFINITY)] {
        assert_eq!(read(s), d, "{s:?}");
    }
    for s in ["0x", "-0x1", "0xg", "1 2", "inf", "NaN", "e5", ".", "1_0", "--1", "infinity"] {
        assert!(read(s).is_nan(), "{s:?}");
    }
    // Ties go to even, and a bit far below breaks one.
    assert_eq!(read("0x20000000000001"), 9007199254740992.0);
    assert_eq!(read("0x20000000000003"), 9007199254740996.0);
    assert_eq!(read("0x200000000000010000000000000000000001"), read("0x200000000000020000000000000000000000"));
    for (d, i) in [(4294967295.0, -1), (2147483648.0, i32::MIN), (-2147483649.0, i32::MAX), (1e300, 0), (-1.9, -1), (6442450944.5, -2147483648), (f64::NAN, 0)] {
        assert_eq!(to_int32(d), i, "{d}");
    }
}

/// The store's symbols, with the heap moving at every allocation: numbered from 0 in the order made, each its own
/// value, and a key gives its symbol back, with its description, however many collections went by.
#[test]
fn a_symbols_number_and_description_outlive_every_collection() {
    use sg_vm::{Key, Kind};
    let store = Model::new(64, 1);
    store.set_top(8);
    let r = store.registers();
    let units: Vec<u16> = "first".encode_utf16().collect();
    r[0].set(store.new_string(&units).unwrap());
    r[1].set(store.new_symbol(&r[0]).unwrap());
    r[2].set(Value::undefined());
    r[3].set(store.new_symbol(&r[2]).unwrap());
    r[4].set(store.new_symbol(&r[0]).unwrap());
    assert_eq!(r[1].get().kind(), Kind::Symbol);
    assert_eq!([1, 3, 4].map(|i| store.symbol_key(r[i].get())), [Key::Symbol(0), Key::Symbol(1), Key::Symbol(2)]);
    assert_ne!(r[1].get().bits(), r[4].get().bits());
    // Nothing on the register stack holds the symbols now: only their numbers keep them.
    for i in [0, 1, 3, 4] {
        r[i].set(Value::undefined());
    }
    for _ in 0..3 {
        r[5].set(store.new_string(&[120]).unwrap());
    }
    assert!(store.collections() >= 3);
    for round in 0..2 {
        let first = store.key_symbol(Key::Symbol(0));
        assert_eq!(store.symbol_key(first), Key::Symbol(0), "round {round}");
        assert_eq!(store.with_string(store.symbol_description(first), <[u16]>::to_vec), units, "round {round}");
        assert!(store.symbol_description(store.key_symbol(Key::Symbol(1))).is_undefined(), "round {round}");
        assert_eq!(store.symbol_key(store.key_symbol(Key::Symbol(2))), Key::Symbol(2), "round {round}");
        r[5].set(store.new_string(&[121]).unwrap());
    }
    r[6].set(store.new_symbol(&r[2]).unwrap());
    assert_eq!(store.symbol_key(r[6].get()), Key::Symbol(3));
}

/// What `Store::with_elements` promises, of the store here: a value in the row is a plain element's, and any other
/// element is a hole there or past its end.
#[test]
fn a_lent_row_has_the_plain_elements_and_holes_for_the_rest() {
    use sg_vm::{Attrs, Class, Key};
    let store = Model::new(64, 0);
    store.set_top(8);
    let r = store.registers();
    r[0].set(Value::null());
    r[1].set(Value::int32(5));
    let make = |class: Class, indices: &[u32]| {
        r[2].set(store.new_object(&r[0], class, 0).unwrap());
        for &i in indices {
            store.define_data(&r[2], Key::Index(i), Attrs::DATA, &r[1]).unwrap();
        }
        r[2].get()
    };
    let row = |object: Value| store.with_elements(object, <[Value]>::to_vec);
    let (five, hole) = (Value::int32(5), Value::hole());
    assert_eq!(row(make(Class::Array, &[0, 1])), None, "not before it is switched on");
    store.lend_elements(true);
    assert_eq!(row(make(Class::Array, &[])), Some(vec![]));
    assert_eq!(row(make(Class::Ordinary, &[0, 1])), Some(vec![five, five]));
    let a = make(Class::Array, &[0, 1, 2]);
    store.remove(a, Key::Index(1));
    store.set_length(a, 9);
    assert_eq!(row(a), Some(vec![five, hole, five]), "a hole, and a length past the row");
    // An index that is not in the row.
    assert_eq!(row(make(Class::Array, &[0, 50])), Some(vec![five]));
    for attrs in [Attrs::NONE, Attrs::ENUMERABLE, Attrs::HIDDEN] {
        let a = make(Class::Array, &[0, 1, 2]);
        store.define_data(&r[2], Key::Index(1), attrs, &r[1]).unwrap();
        assert_eq!(row(a), Some(vec![five, hole, five]), "{attrs:?}");
    }
    let a = make(Class::Array, &[0, 1, 2]);
    store.define_accessor(&r[2], Key::Index(0), Attrs::ACCESSOR.with(Attrs::ENUMERABLE), &r[0], &r[0]).unwrap();
    assert_eq!(row(a), Some(vec![hole, five, five]));
    // Those that answer for an index themselves.
    assert_eq!(row(make(Class::String, &[])), None);
    assert_eq!(row(make(Class::Arguments, &[0])), None);
}

/// A store keeps an object's class as its number and answers through `Class::from_u8`: every class is at its own
/// number in `Class::ALL`, and the number after the last is none.
#[test]
fn every_class_comes_back_from_its_number() {
    use sg_vm::Class;
    for (i, class) in Class::ALL.iter().copied().enumerate() {
        assert_eq!(class as usize, i, "{class:?} is out of its place in Class::ALL");
        assert_eq!(Class::from_u8(class as u8), Some(class));
    }
    assert_eq!(Class::from_u8(Class::ALL.len() as u8), None);
    assert_eq!(Class::from_u8(u8::MAX), None);
}

/// `Store::put_element` by its contract, on an object with the elements 10, a hole and 12, and as an array of length 4.
/// Every refusal leaves the object as it was.
#[test]
fn an_element_is_put_in_one_step_only_where_nothing_else_can_happen() {
    use sg_vm::{Attrs, Class, Key};
    type Change = fn(&Model, &[Cell<Value>]);
    const PROTO: usize = 1;
    const OBJECT: usize = 2;
    const VALUE: usize = 3;
    fn nothing(_: &Model, _: &[Cell<Value>]) {}
    fn proto_has_1(store: &Model, r: &[Cell<Value>]) {
        store.define_data(&r[PROTO], Key::Index(1), Attrs::DATA, &r[VALUE]).unwrap();
    }
    fn proto_has_0(store: &Model, r: &[Cell<Value>]) {
        store.define_data(&r[PROTO], Key::Index(0), Attrs::DATA, &r[VALUE]).unwrap();
    }
    fn proto_hides_1(store: &Model, r: &[Cell<Value>]) {
        store.define_data(&r[PROTO], Key::Index(1), Attrs::NONE, &r[VALUE]).unwrap();
    }
    fn proto_of_proto_has_1(store: &Model, r: &[Cell<Value>]) {
        proto_has_1(store, r);
        let between = store.new_object(&r[PROTO], Class::Ordinary, 0).unwrap();
        store.set_proto(r[OBJECT].get(), between);
    }
    fn proto_is_a_string(store: &Model, r: &[Cell<Value>]) {
        let text = store.new_object(&r[PROTO], Class::String, 1).unwrap();
        store.set_proto(r[OBJECT].get(), text);
    }
    let closed: Change = |store, r| store.prevent_extensions(r[OBJECT].get());
    let fixed: Change = |store, r| store.freeze_length(r[OBJECT].get());
    let read_only: Change = |store, r| store.define_data(&r[OBJECT], Key::Index(0), Attrs::ENUMERABLE, &r[VALUE]).unwrap();
    let hidden: Change = |store, r| store.define_data(&r[OBJECT], Key::Index(1), Attrs::WRITABLE, &r[VALUE]).unwrap();
    let accessor: Change =
        |store, r| store.define_accessor(&r[OBJECT], Key::Index(1), Attrs::ACCESSOR, &r[0], &r[0]).unwrap();
    let longest: Change = |store, r| store.set_length(r[OBJECT].get(), u32::MAX);
    let cases: &[(&str, Class, Change, u32, bool)] = &[
        ("an element", Class::Array, nothing, 0, true),
        ("a hole", Class::Array, nothing, 1, true),
        ("a hole after the last element", Class::Array, nothing, 3, true),
        ("the next index", Class::Array, nothing, 4, true),
        ("a gap", Class::Array, nothing, 5, false),
        ("an element of a closed array", Class::Array, closed, 0, true),
        ("a hole of a closed array", Class::Array, closed, 1, false),
        ("the next index of a closed array", Class::Array, closed, 4, false),
        ("a hole below a fixed length", Class::Array, fixed, 1, true),
        ("the next index at a fixed length", Class::Array, fixed, 4, false),
        ("a read-only element", Class::Array, read_only, 0, false),
        ("an element that is not enumerable", Class::Array, hidden, 1, false),
        ("an accessor", Class::Array, accessor, 1, false),
        ("the index 2^32 - 1", Class::Array, longest, u32::MAX, false),
        ("an element the prototype has too", Class::Array, proto_has_0, 0, true),
        ("a hole over an element of the prototype", Class::Array, proto_has_1, 1, false),
        ("a hole over a read-only one", Class::Array, proto_hides_1, 1, false),
        ("a hole over one further up", Class::Array, proto_of_proto_has_1, 1, false),
        ("a hole over a string's characters", Class::Array, proto_is_a_string, 1, false),
        ("an element of an ordinary object", Class::Ordinary, nothing, 0, true),
        ("a new one of an ordinary object", Class::Ordinary, nothing, 1, false),
        ("an element of a string wrapper", Class::String, nothing, 0, false),
        ("an element of an arguments object", Class::Arguments, nothing, 0, false),
    ];
    for &(name, class, change, index, want) in cases {
        for puts in [false, true] {
            let store = Model::new(4, 1);
            store.put_elements(puts);
            store.set_top(4);
            let r = store.registers();
            r[0].set(Value::null());
            r[PROTO].set(store.new_object(&r[0], Class::Ordinary, 0).unwrap());
            r[OBJECT].set(store.new_object(&r[PROTO], class, 1).unwrap());
            for (i, n) in [(0, 10), (1, 11), (2, 12)] {
                r[VALUE].set(Value::int32(n));
                store.define_data(&r[OBJECT], Key::Index(i), Attrs::DATA, &r[VALUE]).unwrap();
            }
            store.remove(r[OBJECT].get(), Key::Index(1));
            if class == Class::Array {
                store.set_length(r[OBJECT].get(), 4);
            }
            change(&store, r);
            let state = || {
                let mut keys = Vec::new();
                store.own_keys(r[OBJECT].get(), &mut keys);
                keys.into_iter()
                    .map(|k| (k, store.own(r[OBJECT].get(), k).unwrap()))
                    .map(|(k, p)| (k, p.attrs, p.value.as_int32()))
                    .collect::<Vec<_>>()
            };
            let mut after = state();
            r[VALUE].set(Value::int32(7));
            let done = store.put_element(&r[OBJECT], index, &r[VALUE]).unwrap();
            assert_eq!(done, want && puts, "{name}");
            if done {
                after.retain(|(k, ..)| *k != Key::Index(index));
                after.insert(
                    after.iter().filter(|(k, ..)| matches!(k, Key::Index(i) if *i < index)).count(),
                    (Key::Index(index), Attrs::DATA, Some(7)),
                );
                if class == Class::Array {
                    assert_eq!(store.length(r[OBJECT].get()), 4.max(index + 1), "{name}");
                    after.last_mut().unwrap().2 = Some(4.max(index as i32 + 1));
                }
            }
            assert_eq!(state(), after, "{name}");
        }
    }
}

/// Nothing stored under an index is no proof for every class, so the store asks the class of the object and of each one it
/// inherits from, and leaves a class that is not known to store its indices to the general way.
#[test]
fn a_class_that_may_answer_for_its_indices_goes_the_general_way() {
    use sg_vm::{Attrs, Class, Key};
    assert!(!Class::String.stores_its_indices() && !Class::Arguments.stores_its_indices());
    for class in Class::ALL.iter().copied() {
        let store = Model::new(4, 1);
        store.put_elements(true);
        store.lend_elements(true);
        store.set_top(4);
        let r = store.registers();
        r[0].set(Value::null());
        r[3].set(Value::int32(7));
        r[1].set(store.new_object(&r[0], class, 4).unwrap());
        r[2].set(store.new_object(&r[1], Class::Ordinary, 0).unwrap());
        r[2].set(store.new_object(&r[2], Class::Array, 0).unwrap());
        let inherits = store.put_element(&r[2], 0, &r[3]).unwrap();
        assert_eq!(inherits, class.stores_its_indices(), "an array that inherits from {class:?}");
        store.define_data(&r[1], Key::Index(0), Attrs::DATA, &r[3]).unwrap();
        assert_eq!(store.put_element(&r[1], 0, &r[3]).unwrap(), class.stores_its_indices(), "an element of {class:?}");
        assert_eq!(store.with_elements(r[1].get(), |_| ()).is_some(), class.stores_its_indices(), "a row of {class:?}");
    }
}

/// The longest string is `MAX_STRING_LENGTH` units: that many fit, one more does not, and neither does a length too
/// long to count. The program that reaches the limit through the engine needs gigabytes; this is the same question.
#[test]
fn a_string_fits_up_to_the_longest_and_no_further() {
    use sg_vm::{string_fits, MAX_STRING_LENGTH};
    assert_eq!(MAX_STRING_LENGTH, 536_870_888);
    assert!(string_fits(Some(0)));
    assert!(string_fits(Some(MAX_STRING_LENGTH - 1)));
    assert!(string_fits(Some(MAX_STRING_LENGTH)));
    assert!(!string_fits(Some(MAX_STRING_LENGTH + 1)));
    assert!(!string_fits((1usize << 28).checked_add(1 << 28)));
    assert!(string_fits((1usize << 28).checked_add((1 << 28) - 24)));
    assert!(!string_fits(usize::MAX.checked_add(1)));
    assert!(!string_fits(None));
}
