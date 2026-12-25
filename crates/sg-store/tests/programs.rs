//! Programs run on the heap store and on the stand-in, which must print the same lines and end the same way.

#[path = "../../sg-vm/tests/every_store/mod.rs"]
mod every_store;

use sg_bytecode::compile;
use sg_store::HeapStore;
use sg_vm::model::Model;
use sg_vm::{BytesInfo, Halt, Kind, OutOfMemory, Store, Vm, Word};
use std::time::Instant;

fn run<S: Store>(store: S, source: &str) -> String {
    let mut vm = Vm::new(store).expect("an empty heap has room");
    assert!(sg_builtins::install(&vm).is_ok(), "the library fits an empty heap");
    vm.set_native_stack(1 << 20);
    let main = compile(source, 1 << 20).unwrap_or_else(|e| panic!("{e:?}: {source}"));
    let program = vm.load(&main).expect("good bytecode");
    let end = vm.run(program).map(|_| ()).map_err(|_| vm.thrown_name());
    format!("{:?} {end:?}", vm.output())
}

const PROGRAMS: &[&str] = &[
    // Strings, atoms and environments that closures keep.
    "var f = []; for (let i = 0; i < 40; i++) f.push(function () { return 'n' + i; }); var s = ''; \
     for (var j = 0; j < f.length; j += 7) s += f[j](); print(s);",
    // Named properties past the inline slots and past a shared shape, then deletion.
    "var o = {}; for (var i = 0; i < 1100; i++) o['k' + i] = i; delete o.k3; print(Object.keys(o).length, o.k4, o.k1099, o.k3);",
    // Elements: holes, a far index, a shorter length.
    "var a = [1, 2, 3]; a[10] = 4; a[5000] = 5; print(a.length, a.join('.').length, Object.keys(a)); a.length = 2; \
     print(a, a.length, Object.keys(a));",
    // Accessors, frozen objects and arrays.
    "var o = { _v: 1, get v() { return this._v; }, set v(x) { this._v = x; } }; o.v = 7; var a = [1, 2]; \
     Object.freeze(o); Object.freeze(a); o._v = 9; a[0] = 9; print(o.v, a, Object.isFrozen(o), Object.isFrozen(a));",
    // Prototypes and classes with private members.
    "class A { #x = 1; get x() { return this.#x; } bump() { this.#x++; } } class B extends A {} var b = new B(); \
     b.bump(); print(b.x, b instanceof A, Object.getPrototypeOf(B) === A);",
    // Globals: defined, redefined, deleted and listed.
    "var g = 1; h = 2; globalThis.i = 3; print(g + h + i, delete globalThis.h, delete globalThis.g, typeof h, globalThis.g, Object.keys(globalThis));",
    // A throw that nothing catches.
    "var o = null; o.x;",
    // Symbols: descriptions, keys that outlive every other hold on their symbol, the registry.
    "var o = {}; for (var i = 0; i < 40; i++) o[Symbol('k' + i)] = i; var s = Object.getOwnPropertySymbols(o); \
     print(s.length, s[39].description, o[s[17]], Symbol.for('a') === Symbol.for('a'), Symbol.keyFor(Symbol.for('b')));",
    "var s = Symbol(); var w = Object(s); var o = {}; o[w] = 1; var f = { [Symbol.iterator]() {} }; \
     print(typeof w, o[s], f[Symbol.iterator].name, String(s === w.valueOf()), Symbol.iterator.description);",
    // Array iterators (a class of their own), spread and the rest parameter.
    "function f(...r) { return r.length } var a = [1, 2, 3]; var s = ''; for (var x of a) s += x; var i = a.entries(); \
     print(s, f(...a, ...a), [...a.keys()].join(), i.next().value.join(), Object.prototype.toString.call(i));",
    // A shorter length: elements, far indices, and one that cannot be deleted.
    "var a = []; for (var i = 0; i < 40; i++) a[i] = i; a[9000] = 1; a.pop(); a.length = 30; a.pop(); print(a.length, a[28], a[29]); \
     Object.defineProperty(a, 7, { value: 'fixed', configurable: false }); a[5000] = 2; a.length = 0; print(a.length, a[7], a[8]); \
     a.length = 12; a[11] = 3; print(a.length, a.join());",
    // BigInts: constants, signs, lengths from no limb to some hundred, held by closures, properties and wrappers.
    "var f = []; for (let i = 0n; i < 20n; i++) f.push(() => i * -18446744073709551616n); print(f.map(g => g()).join()); \
     var o = { a: 5n, [7n]: 'seven' }; o.b = Object(o.a); o.a = -o.a; print(o.a, o.b + 1n, o[7], typeof o.b, typeof o.a, Object.keys(o));",
    "var n = 1n; for (var i = 1n; i <= 60n; i++) n *= i; print(n, -n % 1000007n, n / (n - 1n), n - n, 0n === -0n, n.toString(16)); \
     var w = 1n << 20000n; w -= 1n; print(w.toString(36).length, w >> 19990n, (w & 0xffffffffffffffffffn) + 1n, w === (1n << 20000n) - 1n);",
    "print([3n, -1n, 2n, 0n].sort().join(), [1n, 2n].indexOf(2n), 2n > ['1.5'], 9007199254740993n == '9007199254740993', BigInt.asIntN(64, 1n << 63n)); \
     try { 1n + 1; } catch (e) { print(e.message); } try { 1n / 0n; } catch (e) { print(e.message); } throw 1n;",
    // Buffers: made, cut, resized, given away; what they refuse; held by objects and dropped.
    "var b = new ArrayBuffer(100000, { maxByteLength: 200000 }); b.resize(150000); b.resize(10); var c = b.transfer(70000); \
     print(b.detached, b.byteLength, b.maxByteLength, c.byteLength, c.maxByteLength, c.resizable, c.slice(5, -5).byteLength); \
     var d = c.transferToFixedLength(); print(d.resizable, d.byteLength, c.detached, ArrayBuffer.isView(d), Object.prototype.toString.call(d));",
    "function t(f) { try { print(f()); } catch (e) { print(e.name, e.message); } } var b = new ArrayBuffer(8, { maxByteLength: 16 }); \
     t(() => b.resize(17)); t(() => new ArrayBuffer(-1)); t(() => new ArrayBuffer(9, { maxByteLength: 8 })); t(() => new ArrayBuffer(2 ** 34)); \
     t(() => new ArrayBuffer(2 ** 40)); t(() => new ArrayBuffer(1, { maxByteLength: 2 ** 34 }).maxByteLength); b.transfer(); t(() => b.slice(0)); t(() => b.resize(1)); \
     class B extends ArrayBuffer { constructor(n) { super(n); this.n = n; } } var s = new B(9).slice(2); t(() => s.n + ' ' + (s instanceof B));",
    "var keep = []; for (var i = 0; i < 60; i++) { var b = new ArrayBuffer(i * 3000, { maxByteLength: 1e6 }); keep[i % 7] = { b, n: i }; } \
     print(keep.map(k => k.n + ':' + k.b.byteLength).join());",
    "var keep = []; for (var i = 0; i < 300; i++) keep.push({ n: i, s: 'item ' + i }); print(keep[299].s);",
];

#[test]
fn a_shorter_length_walks_only_what_it_removes() {
    let store = HeapStore::new(1 << 14, 0);
    let walked = store.walked();
    let said = run(
        store,
        "var a = []; for (var i = 0; i < 5000; i++) a[i] = i; for (var j = 0; j < 200; j++) a.pop(); \
         a.length = 4000; a.length = 9000; print(a.length, a[3999]);",
    );
    assert!(said.contains("9000 3999"), "{said}");
    assert!(walked.get() < 2_000, "walked {}", walked.get());
}

#[test]
fn programs_end_as_on_the_stand_in() {
    for source in PROGRAMS {
        let expected = run(Model::new(1 << 14, 0), source);
        assert_eq!(run(HeapStore::new(1 << 14, 0), source), expected, "{source}");
    }
}

#[test]
fn programs_end_the_same_with_a_collection_at_every_allocation() {
    for source in PROGRAMS {
        let expected = run(Model::new(1 << 14, 0), source);
        let clock = Instant::now();
        assert_eq!(run(HeapStore::new(1 << 14, 1), source), expected, "{source}");
        println!("{:?} {}", clock.elapsed(), &source[..source.len().min(60)]);
    }
}

/// What the store is given comes back, also after collections that moved it, and a kept one stays.
#[test]
fn a_bigint_reads_back_as_it_was_made() {
    let store = HeapStore::new(4, 1);
    store.set_top(1);
    let long: Vec<u64> = (1..=3000).map(|i| u64::MAX / i).collect();
    let values: [(bool, &[u64]); 7] =
        [(false, &[]), (false, &[1]), (true, &[1]), (false, &[0, 1]), (true, &[u64::MAX, 0, 7]), (false, &long), (true, &long)];
    let read = |v, (negative, limbs): (bool, &[u64])| store.with_bigint(v, |n, l| n == negative && l == limbs);
    let kept = values.map(|(negative, limbs)| store.keep_bigint(negative, limbs).expect("room"));
    for value in values {
        let register = &store.registers()[0];
        register.set(store.new_bigint(value.0, value.1).expect("room"));
        assert_eq!(register.get().kind(), Kind::BigInt);
        for _ in 0..5 {
            store.new_string(&[0x61; 9]).expect("room");
            assert!(read(register.get(), value), "{value:?}");
        }
    }
    for (atom, value) in kept.into_iter().zip(values) {
        assert!(read(store.atom(atom), value), "{value:?}");
    }
    let text: Vec<u16> = "after them".encode_utf16().collect();
    let atom = store.intern(&text).expect("room");
    assert!(store.with_string(store.atom(atom), |units| units == text));
}

/// This store keeps no tables yet. The program stops: it is not told of an error it could catch.
#[test]
fn a_map_or_set_stops_the_program() {
    for source in ["new Map();", "try { new Set([1]); } catch (e) {} print('went on');", "Map.groupBy([1], x => x);"] {
        let mut vm = Vm::new(HeapStore::new(1 << 14, 0)).expect("an empty heap has room");
        assert!(sg_builtins::install(&vm).is_ok(), "the library fits an empty heap");
        vm.set_native_stack(1 << 20);
        let main = compile(source, 1 << 20).unwrap_or_else(|e| panic!("{e:?}: {source}"));
        let program = vm.load(&main).expect("good bytecode");
        let end = vm.run(program).map(|_| ());
        assert!(matches!(end, Err(Halt::Unsupported("a map or set on a store without tables"))), "{end:?}: {source}");
        assert!(vm.output().is_empty(), "{source}");
    }
}

#[test]
fn bytes_do_what_vectors_would() {
    for seed in 1..=10 {
        every_store::against_vectors(&HeapStore::new(64, 0), seed, 1000);
        every_store::against_vectors(&HeapStore::new(64, 1), seed, 200);
    }
}

/// Maximums take no memory, but all of them together have a limit. Dropped and detached ones no longer count.
#[test]
fn maximums_have_a_limit_together() {
    for stress in [0, 1] {
        every_store::maximums_of(&HeapStore::new(100, stress));
    }
}

/// One of a gigabyte does not fit this heap; one that is longer is refused whatever there is room for.
#[test]
fn what_there_is_no_memory_for_is_refused_and_changes_nothing() {
    let store = HeapStore::new(4, 0);
    let cell = &store.registers()[0];
    store.set_top(1);
    for length in [1 << 30, (1 << 30) + 1, 1 << 40, u64::MAX] {
        assert_eq!(store.new_bytes(length, None).err(), Some(OutOfMemory));
        cell.set(store.new_bytes(4, Some(1 << 34)).expect("a maximum takes no memory"));
        assert!(store.write_bytes(cell.get(), 0, [1, 2, 3, 4]));
        let refused = if length <= 1 << 34 { Err(OutOfMemory) } else { Ok(false) };
        assert_eq!(store.set_bytes_length(cell, length), refused);
        assert_eq!(store.transfer_bytes(cell, length, None).err(), Some(OutOfMemory));
        assert_eq!(store.read_bytes(cell.get(), 0), Some([1, 2, 3, 4]));
        assert_eq!(store.bytes_info(cell.get()), BytesInfo { length: 4, maximum: Some(1 << 34), detached: false });
    }
}
