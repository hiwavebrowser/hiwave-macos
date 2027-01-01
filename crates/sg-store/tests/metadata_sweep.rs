//! Regression and plateau tests for safe-point metadata sweeping (`ShapeTable`, dynamic atoms, and dynamic symbols)
//! in `HeapStore` (P1-5).

use sg_bytecode::compile_script;
use sg_store::HeapStore;
use sg_vm::{Listed, Store, Vm, Word};
use std::rc::Rc;

fn compile_ok(source: &str) -> Rc<sg_bytecode::Function> {
    compile_script(source, 4 << 20).expect("compile")
}

fn on_big_stack(f: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .name("metadata-sweep".into())
        .stack_size(16 << 20)
        .spawn(f)
        .expect("spawn")
        .join()
        .expect("test panicked");
}

fn make_vm() -> Vm<HeapStore> {
    let vm = Vm::new(HeapStore::new(1 << 16, 0)).expect("vm");
    sg_builtins::install(&vm).expect("install builtins");
    vm
}

fn eval_text(vm: &Vm<HeapStore>, source: &str) -> String {
    let f = compile_ok(source);
    let main = vm.load(&f).expect("load");
    let v = vm.run(main).expect("run");
    vm.store.with_string(v, String::from_utf16_lossy)
}

#[test]
fn unique_property_churn_reaches_flat_plateau() {
    on_big_stack(|| {
        let vm = make_vm();
        eval_text(
            &vm,
            "globalThis.liveObj = {}; \
             for (let i = 0; i < 8; i++) liveObj['keep_' + i] = i * 10; \
             globalThis.dictObj = { a: 1, b: 2, c: 3 }; \
             delete dictObj.b; \
             dictObj['dict_keep'] = 77; \
             ''",
        );
        vm.end_of_turn().unwrap();
        vm.collect();

        let churn_id = vm
            .load(&compile_ok(
                "globalThis.round = (globalThis.round || 0) + 1; \
                 for (let i = 0; i < 400; i++) { \
                   let o = {}; \
                   o['dyn_' + round + '_' + i] = i; \
                   o['dyn2_' + round + '_' + i] = i + 1; \
                 } \
                 'ok'",
            ))
            .expect("load churn");

        let mut post_shapes = Vec::new();
        let mut post_atoms = Vec::new();
        let mut post_bytes = Vec::new();

        for round in 0..6 {
            let _ = vm.run(churn_id).expect("run churn");

            let before_shapes = vm.store.live_shapes();
            let before_atoms = vm.store.live_atoms();
            vm.end_of_turn().unwrap();
            vm.collect();
            let after_shapes = vm.store.live_shapes();
            let after_atoms = vm.store.live_atoms();
            let after_bytes = vm.store.used_bytes();

            assert!(
                before_shapes > after_shapes + 300,
                "round {round}: shapes should drop after sweep ({before_shapes} -> {after_shapes})"
            );
            assert!(
                before_atoms > after_atoms + 700,
                "round {round}: atoms should drop after sweep ({before_atoms} -> {after_atoms})"
            );

            post_shapes.push(after_shapes);
            post_atoms.push(after_atoms);
            post_bytes.push(after_bytes);
        }

        assert_eq!(post_shapes[1], post_shapes[5], "live shapes should plateau: {post_shapes:?}");
        assert_eq!(post_atoms[1], post_atoms[5], "live atoms should plateau: {post_atoms:?}");
        assert!(
            post_bytes[5] <= post_bytes[1] + 32 * 1024,
            "used heap bytes should stay on a flat plateau: {post_bytes:?}"
        );

        assert_eq!(
            eval_text(
                &vm,
                "let ok = Object.keys(liveObj).join(',') + '|' + liveObj.keep_7 + '|' + dictObj.dict_keep; \
                 let reused = {}; reused['dyn_1_0'] = 999; \
                 ok + '|' + reused['dyn_1_0'];"
            ),
            "keep_0,keep_1,keep_2,keep_3,keep_4,keep_5,keep_6,keep_7|70|77|999"
        );
    });
}

#[test]
fn symbol_property_and_ephemeral_churn_reaches_flat_plateau() {
    on_big_stack(|| {
        let vm = make_vm();
        eval_text(
            &vm,
            "globalThis.liveSymObj = {}; \
             { let hidden = Symbol('only-in-shape'); liveSymObj[hidden] = 1234; } \
             globalThis.liveSym = Symbol('still-referenced'); \
             { let deadHolder = {}; deadHolder[liveSym] = 55; } \
             globalThis.regSym = Symbol.for('registry-keep'); \
             ''",
        );
        vm.end_of_turn().unwrap();
        vm.collect();

        let churn_id = vm
            .load(&compile_ok(
                "for (let i = 0; i < 300; i++) { \
                   Symbol('ephemeral_' + i); \
                   let o = {}; \
                   let s = Symbol('prop_' + i); \
                   o[s] = i; \
                 } \
                 'ok'",
            ))
            .expect("load symbol churn");

        let mut post_shapes = Vec::new();
        let mut post_symbols = Vec::new();
        let mut post_bytes = Vec::new();

        for round in 0..6 {
            let _ = vm.run(churn_id).expect("run symbol churn");
            let before_symbols = vm.store.live_symbols();
            vm.end_of_turn().unwrap();
            vm.collect();
            let after_shapes = vm.store.live_shapes();
            let after_symbols = vm.store.live_symbols();
            let after_bytes = vm.store.used_bytes();

            assert!(
                before_symbols > after_symbols + 250,
                "round {round}: dead symbols should be reclaimed ({before_symbols} -> {after_symbols})"
            );
            post_shapes.push(after_shapes);
            post_symbols.push(after_symbols);
            post_bytes.push(after_bytes);
        }

        assert_eq!(post_shapes[0], post_shapes[5], "symbol shapes should plateau: {post_shapes:?}");
        assert_eq!(post_symbols[0], post_symbols[5], "live symbols should plateau: {post_symbols:?}");
        assert!(
            post_bytes[5] <= post_bytes[0] + 32 * 1024,
            "heap bytes should plateau across symbol churn: {post_bytes:?}"
        );

        assert_eq!(
            eval_text(
                &vm,
                "let syms = Object.getOwnPropertySymbols(liveSymObj); \
                 [syms.length, syms[0].description, liveSymObj[syms[0]], liveSym.description, \
                  Symbol.for('registry-keep') === regSym, Symbol.keyFor(regSym)].join('|');"
            ),
            "1|only-in-shape|1234|still-referenced|true|registry-keep"
        );
    });
}

#[test]
fn repeated_realm_navigation_churn_reaches_flat_plateau() {
    on_big_stack(|| {
        let vm = make_vm();
        let page_id = vm
            .load(&compile_ok(
                "let bag = []; \
                 for (let i = 0; i < 200; i++) { \
                   let o = {}; \
                   o['nav_key_' + i] = i; \
                   o[Symbol('nav_sym_' + i)] = i * 2; \
                   bag.push(o); \
                 } \
                 bag.length",
            ))
            .expect("load page");

        let mut post_shapes = Vec::new();
        let mut post_atoms = Vec::new();
        let mut post_symbols = Vec::new();
        let mut post_bytes = Vec::new();

        for _nav in 0..8 {
            let realm = vm.new_realm().expect("new realm");
            vm.with_realm(realm, || sg_builtins::install(&vm)).expect("install realm");
            let len = vm.run_in_realm(realm, page_id).expect("run page");
            assert_eq!(len.as_int32(), Some(200));
            vm.drop_realm(realm);
            vm.end_of_turn().unwrap();
            vm.collect();

            post_shapes.push(vm.store.live_shapes());
            post_atoms.push(vm.store.live_atoms());
            post_symbols.push(vm.store.live_symbols());
            post_bytes.push(vm.store.used_bytes());
        }

        assert_eq!(post_shapes[1], post_shapes[7], "shapes should plateau across navigations: {post_shapes:?}");
        assert_eq!(post_atoms[1], post_atoms[7], "atoms should plateau across navigations: {post_atoms:?}");
        assert_eq!(post_symbols[1], post_symbols[7], "symbols should plateau across navigations: {post_symbols:?}");
        assert!(
            post_bytes[7] <= post_bytes[1] + 64 * 1024,
            "heap bytes should plateau across navigations: {post_bytes:?}"
        );
    });
}

#[test]
fn turn_end_auto_sweep_bounds_churn_without_explicit_collect() {
    on_big_stack(|| {
        let vm = make_vm();
        let turn_id = vm
            .load(&compile_ok(
                "globalThis.turn = (globalThis.turn || 0) + 1; \
                 for (let i = 0; i < 600; i++) { \
                   let o = {}; \
                   o['auto_' + turn + '_' + i] = i; \
                 } \
                 turn",
            ))
            .expect("load turn");

        for _ in 0..12 {
            let _ = vm.run(turn_id).expect("run turn");
            vm.end_of_turn().unwrap();
        }

        assert!(
            vm.store.live_shapes() < 3000,
            "auto end_of_turn sweep should bound live shapes well below 7200, got {}",
            vm.store.live_shapes()
        );
        assert!(
            vm.store.live_atoms() < 3000,
            "auto end_of_turn sweep should bound live atoms well below 7200, got {}",
            vm.store.live_atoms()
        );
    });
}

/// A `for-in` loop can stay open over many turns, and `Object.assign` over a setter that runs for long. The number of
/// a shape that was swept in between is given to another shape, here to a later one of the same object.
#[test]
fn a_shape_number_used_again_is_not_taken_for_the_old_shape() {
    on_big_stack(|| {
        let mut used_again = 0;
        for between in 0..60 {
            let vm = make_vm();
            eval_text(
                &vm,
                "var kept = []; for (var i = 0; i < 40; i++) kept.push({['other' + i]: 1}); \
                 var o = {first: 1, second: 2, third: 3}, seen = []; \
                 var loop = (function* () { for (var k in o) { seen.push(k); yield; } })(); loop.next(); ''",
            );
            let object = || {
                let id = vm.load(&compile_ok("o")).expect("load");
                vm.store.shape_now(vm.run(id).expect("run")).expect("an ordinary object")
            };
            let before = object();
            eval_text(&vm, "delete o.third; ''");
            vm.end_of_turn().unwrap();
            vm.collect();
            eval_text(&vm, &format!("for (var i = 0; i < {between}; i++) kept.push({{['new' + i]: 1}}); o.fourth = 4; ''"));
            let after = object();
            assert_ne!(before, after);
            used_again += usize::from(before.shape == after.shape);
            assert_eq!(eval_text(&vm, "loop.next(); loop.next(); loop.next(); seen.join()"), "first,second");
        }
        assert!(used_again > 0, "no number was used again: the test shows nothing");
    });
}

/// `Object.assign` copies from the shape only where no code it runs can add to what there is to copy, and for the
/// sources that programs mostly have.
#[test]
fn what_object_assign_copies_from_the_shape() {
    on_big_stack(|| {
        let vm = make_vm();
        let places = |source: &str, what| {
            let id = vm.load(&compile_ok(source)).expect("load");
            let mut out = Vec::new();
            vm.store.listing(vm.run(id).expect("run"), what, &mut out).map(|_| out.len())
        };
        for (source, count) in [
            ("({})", 0),
            ("({a: 1, b: 2})", 2),
            ("[]", 0),
            ("Object.assign([], {a: 1})", 1),
            ("Object.assign(Object.create(null), {a: 1})", 1),
            ("JSON.parse('{\"a\": 1, \"b\": [2]}')", 2),
            ("new (class { a = 1; b = 2; #c = 3; get d() { return 4; } })()", 2),
            ("new (function F() { this.a = 1; })()", 1),
            ("(function () { var o = {a: 1, b: 2}; delete o.b; return o; })()", 1),
        ] {
            assert_eq!(places(source, Listed::Copy), Some(count), "{source}");
        }
        for source in [
            "Object.defineProperty({a: 1}, 'b', {value: 2, configurable: true})",
            "Object.defineProperty({a: 1}, Symbol(), {value: 2, configurable: true})",
            "({a: 1, [Symbol.iterator]: 2})",
            "({a: 1, get b() { return 2; }})",
            "[1]",
            "({a: 1, 0: 2})",
            // Without a key that is not its last, an object has a shape of its own.
            "(function () { var o = {a: 1, b: 2}; delete o.a; return o; })()",
        ] {
            assert_eq!(places(source, Listed::Copy), None, "{source}");
        }
        assert_eq!(places("Object.defineProperty({a: 1}, 'b', {value: 2})", Listed::Values), Some(1));
    });
}
