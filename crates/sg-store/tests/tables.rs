//! The tables of maps and sets on the heap: the test of the stand-in's, and programs whose keys a hash could confuse.

use sg_bytecode::compile;
use sg_store::HeapStore;
use sg_vm::model::Model;
use sg_vm::{Store, Vm};

#[path = "../../sg-vm/tests/tables.rs"]
mod of_the_stand_in;

use of_the_stand_in::against_a_list;

#[test]
fn a_table_on_the_heap_does_what_a_list_would() {
    for seed in 1..=20 {
        against_a_list(&HeapStore::with_seed(64, 0, seed), seed, 3000);
        against_a_list(&HeapStore::with_seed(64, 1, seed), seed, 1000);
    }
}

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
    // BigInts are keys by their value: signs, limbs that differ in one place, and each one made anew.
    "var m = new Map(), n = 0, big = i => (1n << BigInt(i * 7)) * (i % 2 ? 1n : -1n); for (var i = 0; i < 200; i++) m.set(big(i), i); \
     for (i = 0; i < 200; i++) if (m.get(big(i)) === i && !m.has(-big(i)) && !m.has(big(i) + 1n) && !m.has(String(big(i)))) n++; \
     print(n, m.size, m.get(0n), m.set(0n, 'zero').get(-0n), m.has(0), m.delete(big(9)), m.has(big(9)), m.size); \
     var s = new Set([1n, 1, '1', 2n - 1n]); for (i = 0; i < 60; i++) s.add(BigInt(i)); print(s.size, [...s].slice(0, 6).map(x => typeof x).join());",
    // Every kind of key in a table large enough to have its keys hashed.
    "var o = {}, f = function () {}, y = Symbol('y'), m = new Map(); \
     [o, f, y, null, undefined, true, false, NaN, 0, 1.5, 'a', '', '1', 1, Infinity, -1].forEach((k, i) => m.set(k, i)); \
     print(m.size, m.get(o), m.get(f), m.get(y), m.get(null), m.get(undefined), m.get(true), m.get(false), m.get(0 / 0), m.get(-0)); \
     print(m.get(3 / 2), m.get('' + 'a'), m.get(''), m.get(String(1)), m.get(2 - 1), m.get(1 / 0), m.get(-1), m.get({}), m.get(Symbol('y')));",
    // Texts that are made anew for each look-up, and as names of properties too.
    "var m = new Map(), o = {}; for (var i = 0; i < 300; i++) { m.set('key ' + i, i); o['key ' + i] = i; } var n = 0; \
     for (i = 0; i < 300; i++) if (m.get('key ' + i) === i && o['key ' + i] === i && !m.has('key  ' + i)) n++; \
     print(n, m.size, 'key 17'.length, Object.keys(o).length); m.forEach((v, k) => { if (k.length !== ('key ' + v).length) print(k); });",
    // Objects as keys that change their shape, get elements, are frozen.
    "var l = [], s = new Set(); for (var i = 0; i < 100; i++) { l.push({ i }); s.add(l[i]); } \
     for (i = 0; i < 100; i++) { l[i].more = i; l[i][5] = 1; if (i % 3 === 0) Object.freeze(l[i]); if (i % 4 === 0) delete l[i].i; } \
     print(l.every(x => s.has(x)), s.has({}), s.size);",
    // A cache that puts its last used entry at the end and drops the oldest.
    "var m = new Map(), n = 0; for (var i = 0; i < 3000; i++) { var k = 'k' + i * 7 % 90; if (m.has(k)) { n++; m.delete(k); } \
     m.set(k, i); if (m.size > 64) m.delete(m.keys().next().value); } print(n, m.size, [...m.keys()].join());",
    // Walks over a map that is emptied, filled and made anew under them.
    "var m = new Map(); for (var i = 0; i < 40; i++) m.set(i, i); var a = m.keys(), b = m.entries(), s = ''; a.next(); \
     for (i = 0; i < 30; i++) { m.delete(i); s += a.next().value + ' '; m.set('n' + i, i); } print(s, b.next().value); \
     m.clear(); m.set('x', 1); print(a.next().value, b.next().done, a.next().done, m.size);",
    "var a = new Set([1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]), b = new Set([2, 4, 6, 12]); \
     print([...a.union(b)], [...a.intersection(b)], [...a.difference(b)], [...a.symmetricDifference(b)], a.isDisjointFrom(b)); \
     var g = Map.groupBy([1, 2, 3, 4, 5], x => x % 2 ? 'odd' : 'even'); print(g.get('odd'), g.get('even'), g.size);",
];

/// Whatever number the hashes start from: a program cannot tell.
#[test]
fn programs_end_as_on_the_stand_in_with_every_seed() {
    for source in PROGRAMS {
        let expected = run(Model::new(1 << 14, 0), source);
        assert!(expected.ends_with("Ok(())"), "{expected}: {source}");
        for seed in 0..8 {
            assert_eq!(run(HeapStore::with_seed(1 << 14, 0, seed), source), expected, "seed {seed}: {source}");
        }
        assert_eq!(run(HeapStore::new(1 << 14, 0), source), expected, "a random seed: {source}");
        assert_eq!(run(HeapStore::with_seed(1 << 14, 1, 9), source), expected, "every allocation collects: {source}");
    }
}

#[test]
fn a_full_table_refuses_as_on_the_stand_in() {
    let source = "var s = new Set(); try { for (var i = 0; i < 100; i++) s.add(i); } catch (e) { print(i, e.name, e.message); } \
                  for (i = 0; i < 31; i++) s.delete(i); try { s.add('x'); } catch (e) { print(e.message); } s.delete(31); \
                  s.add('x'); print(s.size, [...s][0]); var m = new Map(); try { for (;;) m.set({}, 1); } catch (e) { print(m.size, e.message); }";
    let expected = run(Model::new(1 << 14, 0).with_table_most(64), source);
    assert!(expected.contains("maximum size exceeded"), "{expected}");
    assert_eq!(run(HeapStore::with_seed(1 << 14, 0, 3).with_table_most(64), source), expected);
    assert_eq!(run(HeapStore::with_seed(1 << 14, 1, 3).with_table_most(64), source), expected);
}
