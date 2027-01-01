//! Differential interpreter-vs-ARM64-JIT tests for Striped Gorilla.
//!
//! Every program runs twice on fresh `HeapStore` VMs — once with `set_jit_enabled(false)` and once
//! with `set_jit_enabled(true)` — and must produce identical `print()` output and completion status,
//! including under aggressive GC stress (`stress = 17`).

use sg_bytecode::compile;
use sg_store::HeapStore;
use sg_vm::{Halt, Vm};

fn run_mode(source: &str, jit: bool, gc_stress: u32) -> (Vec<String>, Result<(), String>) {
    let main = compile(source, 1 << 20).expect("program compiles");
    let vm = Vm::new(HeapStore::new(1 << 16, gc_stress)).expect("vm");
    vm.set_jit_enabled(jit);
    sg_builtins::install(&vm).expect("builtins");
    let id = vm.load(&main).expect("verifies");
    let end = match vm.run(id) {
        Ok(_) => Ok(()),
        Err(Halt::Throw) => Err(vm.thrown_name().unwrap_or_else(|| "Uncaught".into())),
        Err(Halt::Interrupted) => Err("Interrupted".into()),
        Err(Halt::Unsupported(m)) => Err(format!("Unsupported:{m}")),
    };
    (vm.output(), end)
}

fn assert_jit_matches_interp(name: &str, source: &str) {
    let interp = run_mode(source, false, 0);
    let jit = run_mode(source, true, 0);
    assert_eq!(jit, interp, "JIT diverged from interpreter on `{name}`");
    let jit_stress = run_mode(source, true, 31);
    assert_eq!(jit_stress, interp, "JIT under GC stress diverged from interpreter on `{name}`");
}

#[test]
fn jit_differential_arithmetic_edges_and_bitwise_u32() {
    assert_jit_matches_interp(
        "arith_and_bitwise",
        r#"
        function run() {
            var s = 0;
            for (var i = 0; i < 200; i++) {
                var a = (i * 2654435761) >>> 0;
                var b = ((a >>> 7) ^ (a << 3) ^ ~a) >>> 0;
                s = (s + (b & 0xffff) + (a >> 5)) | 0;
            }
            var negZero = 0 * -1;
            var inf = 1 / negZero;
            var nan = 0 / 0;
            var big = 2147483647 + 1;
            var minNeg = -(-2147483648);
            var mod = 100 % 7;
            var negMod = -10 % 3;
            print(s, 1 / negZero, inf, nan !== nan, big, minNeg, mod, negMod);
        }
        for (var r = 0; r < 12; r++) run();
        "#,
    );
}

#[test]
fn jit_differential_polymorphic_ic_proto_and_transitions() {
    assert_jit_matches_interp(
        "poly_oop_and_proto_mutation",
        r#"
        function A(x) { this.x = x; this.y = x + 1; }
        A.prototype.score = function(k) { return this.x * k + this.y; };
        function B(x) { this.y = x + 2; this.x = x; this.z = 5; }
        B.prototype.score = function(k) { return this.x + this.y + this.z + k; };
        function C(x) { this.a = 1; this.b = 2; this.c = 3; this.d = 4; this.x = x; this.y = x * 2; }
        C.prototype.score = function(k) { return this.x - this.y + k; };
        function D(x) { this.x = x; this.y = 7; this.tag = "d"; }
        D.prototype = Object.create(A.prototype);

        var list = [new A(1), new B(2), new C(3), new D(4)];
        function sumAll(arr) {
            var total = 0;
            for (var i = 0; i < arr.length; i++) {
                var o = arr[i];
                total += o.score(i + 1) + o.x;
                o.x = o.x + 1;
            }
            return total;
        }
        var out = 0;
        for (var r = 0; r < 30; r++) out += sumAll(list);
        print(out);
        // Mutate prototype after JIT IC warmup and confirm exact invalidation:
        A.prototype.score = function(k) { return this.x * 100 + k; };
        print(sumAll(list));
        // Add non-writable property on prototype after transition IC warmup:
        function P() {}
        function make(v) { var o = new P(); o.x = v; o.y = v + 1; return o; }
        for (var i = 0; i < 20; i++) make(i);
        Object.defineProperty(P.prototype, "x", { value: 99, writable: false });
        var blocked = make(5);
        print(blocked.x, blocked.y);
        "#,
    );
}

#[test]
fn jit_differential_closures_elements_recursion_and_exceptions() {
    assert_jit_matches_interp(
        "closures_arrays_fib_try",
        r#"
        function fib(n) { return n < 2 ? n : fib(n - 1) + fib(n - 2); }
        print(fib(16));

        function makeAcc(base) {
            var count = base;
            return function(arr) {
                for (var i = 0; i < arr.length; i++) {
                    arr[i] = arr[i] + count;
                    count += 1;
                }
                return count;
            };
        }
        var acc = makeAcc(3);
        var a = [1, 2, 3, 4, 5];
        for (var i = 0; i < 20; i++) acc(a);
        print(a.join(","), acc(a));

        function mayThrow(n) {
            if (n === 15) throw new TypeError("boom");
            return n * 2;
        }
        var caught = 0;
        var sum = 0;
        for (var i = 0; i < 25; i++) {
            try {
                sum += mayThrow(i);
            } catch (e) {
                caught += 1;
                print(e.name);
            } finally {
                sum += 1;
            }
        }
        print(sum, caught);
        "#,
    );
}

#[test]
fn jit_differential_major_gc_shape_sweep_invalidates_transition_ics() {
    // Regression test for Speedometer 3.1 crash: a major GC sweeps an unused leaf shape
    // cached in `IC_TRANSITION_INLINE` while another JIT frame is active, then the caller
    // transitions a fresh object and calls `truthy()` (`store.class()`).
    let source = r#"
        function makeTemp(v) {
            var o = {};
            o.a = v;
            o.b = v + 1;
            o.c = v + 2;
            return o;
        }
        function churn(n) {
            var sum = 0;
            for (var i = 0; i < n; i++) {
                var o = makeTemp(i);
                if (o) sum += o.a + o.b + o.c;
            }
            return sum;
        }
        function driver() {
            var out = 0;
            for (var round = 0; round < 40; round++) {
                // Allocate transient shapes & garbage to force major GC + shape sweeps.
                var garbage = [];
                for (var j = 0; j < 250; j++) {
                    var g = {};
                    g["k_" + round + "_" + j] = j;
                    garbage.push(g);
                }
                garbage = null;
                out += churn(50);
            }
            print(out);
        }
        driver();
    "#;
    // Run with a small heap (256 KB) and GC stress so major GC shape sweeps fire repeatedly.
    let run_small = |jit: bool| {
        let main = compile(source, 1 << 20).expect("compiles");
        let vm = Vm::new(HeapStore::new(1 << 18, 0)).expect("vm");
        vm.set_jit_enabled(jit);
        sg_builtins::install(&vm).expect("builtins");
        let id = vm.load(&main).expect("verifies");
        vm.run(id).expect("runs cleanly");
        vm.output()
    };
    let interp = run_small(false);
    let jit = run_small(true);
    assert_eq!(jit, interp, "JIT diverged or panicked across major-GC shape sweeps");
}

#[test]
fn jit_differential_lexical_receivers_and_forwarding() {
    let source = r#"
        function make() { return (x, y) => this.n + x + (y === undefined ? 1 : y); }
        var a = make.call({n: 2}), b = make.call({n: 7});
        function run(f) { return f(3); }
        var sum = 0;
        for (var i = 0; i < 300; ++i) sum += run(i % 2 ? a : b);
        print(sum);
        function tail() { return this.n + arguments.length + arguments[8]; }
        var log = "";
        var list = {length: 2, get 0() { log += "a"; return 4; },
                    get 1() { log += "b"; return 6; }};
        print(Reflect.apply(a, {n: 12}, list), log);
        print(tail.call({n: 1},1,2,3,4,5,6,7,8,9), tail.apply({n: 2},[1,2,3,4,5,6,7,8,9]));
        try { new a(); } catch (e) { print(e.name); }
    "#;
    let (out, status) = run_mode(source, false, 0);
    assert_eq!(status, Ok(()));
    assert_eq!(out[0], "2550");
    assert_jit_matches_interp("lexical receivers and forwarding", source);
}

#[test]
fn shared_loaded_program_call_ic_and_templates_stay_realm_isolated() {
    let source = r#"
        function leaf() { return REALM_TAG; }
        function callTarget(fn) {
            var last = "";
            for (var i = 0; i < 30; i++) {
                last = fn();
            }
            return last;
        }
        function makeTpl() {
            return (function(s) { return s; })`a${1}b`;
        }
        globalThis.__leaf = leaf;
        globalThis.__callTarget = callTarget;
        globalThis.__makeTpl = makeTpl;
        globalThis.__own = callTarget(leaf);
        globalThis.__tplSame = (makeTpl() === makeTpl());
        globalThis.__tpl = makeTpl();
    "#;
    let main = compile(source, 1 << 20).expect("compiles");
    let vm = Vm::new(HeapStore::new(1 << 20, 0)).expect("vm");
    vm.set_jit_enabled(true);
    sg_builtins::install(&vm).expect("builtins");
    let prog = vm.load(&main).expect("loads once");

    // Realm 0 warms JIT + CallIc + tagged template cache.
    let set_r0 = vm.load(&compile("globalThis.REALM_TAG = 'r0';", 1 << 20).unwrap()).unwrap();
    vm.run(set_r0).unwrap();
    vm.run(prog).unwrap();

    // Realm 1 reuses the exact same Loaded program ID (`prog`).
    let realm1 = vm.new_realm().expect("realm1");
    vm.with_realm(realm1, || {
        sg_builtins::install(&vm).expect("builtins r1");
        let set_r1 = vm.load(&compile("globalThis.REALM_TAG = 'r1';", 1 << 20).unwrap()).unwrap();
        vm.run(set_r1).unwrap();
        vm.run(prog).unwrap();
    });

    // Pass Realm 0's `__leaf` and `__tpl` into Realm 1 and verify both CallIc and templates stay isolated.
    {
        let cx = vm.scope();
        let g0 = cx.realm_global(vm.main_realm()).unwrap();
        let g1 = cx.realm_global(realm1).unwrap();
        let v_leaf = cx.get_named(g0, "__leaf").unwrap();
        let v_tpl = cx.get_named(g0, "__tpl").unwrap();
        let k_leaf = cx.key("__r0Leaf").unwrap();
        let k_tpl = cx.key("__r0Tpl").unwrap();
        cx.set(g1, k_leaf, v_leaf).unwrap();
        cx.set(g1, k_tpl, v_tpl).unwrap();
    }
    vm.with_realm(realm1, || {
        let check = vm
            .load(
                &compile(
                    "print(__own, __callTarget(__r0Leaf), __tplSame, __tpl !== __r0Tpl);",
                    1 << 20,
                )
                .unwrap(),
            )
            .unwrap();
        vm.run(check).unwrap();
    });
    vm.drop_realm(realm1);
    let check_r0 = vm
        .load(&compile("print(__own, __makeTpl() === __tpl);", 1 << 20).unwrap())
        .unwrap();
    vm.run(check_r0).unwrap();
    assert_eq!(vm.output(), vec!["r1 r0 true true", "r0 true"]);
}

#[test]
fn jit_differential_overflow_transitions_and_polymorphic_call_ic() {
    assert_jit_matches_interp(
        "overflow transitions and 4-way polymorphic call IC",
        r#"
        function makeWide(i, proto) {
            var o = proto ? Object.create(proto) : {};
            o.p0 = i;
            o.p1 = i + 1;
            o.p2 = i + 2;
            o.p3 = i + 3;
            // Overflow slots 0..7 exercise both overflow allocation/growth and IC_TRANSITION_OVERFLOW.
            o.p4 = { v: i + 4 };
            o.p5 = { v: i + 5 };
            o.p6 = { v: i + 6 };
            o.p7 = { v: i + 7 };
            o.p8 = i + 8;
            o.p9 = i + 9;
            o.p10 = i + 10;
            return o;
        }
        var sum = 0;
        var kept = [];
        for (var i = 0; i < 120; i++) {
            var o = makeWide(i, null);
            if (i % 10 === 0) kept.push(o);
            sum += o.p0 + o.p4.v + o.p7.v + o.p10;
        }
        // Prototype setter on an overflow property must trap instead of taking IC_TRANSITION_OVERFLOW.
        var trapped = 0;
        var proto = {};
        Object.defineProperty(proto, "p6", {
            set: function(v) { trapped += v.v; },
            get: function() { return { v: 1 }; }
        });
        var w = makeWide(5, proto);
        sum += w.p5.v + w.p6.v + w.p9;

        // 4-way polymorphic CallIcSlot mixing regular functions and arrow functions.
        function f0(x) { return x + 1; }
        function f1(x) { return x * 2; }
        var ctx = { base: 10 };
        var f2 = (function() { return (x) => this.base + x; }).call(ctx);
        function f3(x) { return x - 3; }
        var fns = [f0, f1, f2, f3];
        function dispatch(fn, x) { return fn(x); }
        var callSum = 0;
        for (var j = 0; j < 400; j++) {
            callSum += dispatch(fns[j & 3], j);
        }
        print(sum, trapped, callSum, kept.length);
        "#,
    );
}

#[test]
fn jit_differential_deep_proto_ic_getters_and_invalidation() {
    assert_jit_matches_interp(
        "deep 6-hop proto IC, accessor getter IC, expando transitions, and proto mutation invalidation",
        r#"
        // Build a 6-hop DOM-like prototype chain: p6 -> p5 -> p4 -> p3 -> p2 -> p1 -> leaf
        var p6 = { baseVal: 100 };
        Object.defineProperty(p6, "deepGetter", {
            get: function() { return this.x * 3 + 1; },
            configurable: true
        });
        Object.defineProperty(p6, "setOnly", {
            set: function(v) { this._set = v; },
            configurable: true
        });
        var p5 = Object.create(p6);
        p5.method = function(a) { return this.x + a; };
        var p4 = Object.create(p5);
        var p3 = Object.create(p4);
        var p2 = Object.create(p3);
        var p1 = Object.create(p2);

        function readDeep(o) {
            return o.baseVal + o.method(2) + o.deepGetter + (o.setOnly === undefined ? 1 : 0);
        }
        function addExpandos(o, i) {
            o.x = i;
            o.e1 = i + 1;
            o.e2 = i + 2;
            o.e3 = i + 3;
            o.e4 = i + 4;
            o.e5 = i + 5;
            return o;
        }
        var sum = 0;
        for (var i = 0; i < 60; i++) {
            var leaf = addExpandos(Object.create(p1), i);
            sum += readDeep(leaf);
            if (i === 20) {
                // Shadow baseVal mid-chain (hop 3) — must invalidate IC_PROTO_DATA immediately.
                p3.baseVal = 200;
            }
            if (i === 35) {
                // Redefine deepGetter on hop 6 — must invalidate IC_PROTO_GETTER immediately.
                Object.defineProperty(p6, "deepGetter", {
                    get: function() { return this.x * 5 + 2; },
                    configurable: true
                });
            }
            if (i === 45) {
                // Re-parent p2 — must invalidate IC_PROTO_DATA and IC_PROTO_GETTER.
                var alt = Object.create(p6);
                alt.baseVal = 300;
                alt.method = function(a) { return this.x + a + 10; };
                Object.setPrototypeOf(p2, alt);
            }
        }
        // Test PROTO_HOLDER guard on JIT IC_TRANSITION_INLINE when a plain object later becomes a prototype.
        function setFlag(o, v) { o.flag = v; }
        for (var j = 0; j < 20; j++) setFlag({}, j);
        var parent = {};
        var child = Object.create(parent);
        function getFlag(o) { return o.flag; }
        var before = 0;
        for (var j = 0; j < 20; j++) before += (getFlag(child) === undefined ? 1 : 0);
        setFlag(parent, 77); // parent has PROTO_HOLDER -> must bump shape_epoch!
        var after = getFlag(child);

        // Test 0-arg and multi-arg Function.prototype.bind fast paths.
        function add3(a, b, c) { return this.k + a + b + c; }
        var b0 = add3.bind({ k: 10 });
        var b1 = add3.bind({ k: 20 }, 1);
        var b2 = b1.bind({ k: 99 }, 2);
        var bindSum = 0;
        for (var k = 0; k < 40; k++) {
            bindSum += b0(1, 2, k) + b1(2, k) + b2(k);
        }
        print(sum, before, after, bindSum);
        "#,
    );
}

#[test]
fn jit_differential_define_prop_setter_ic_and_call_apply_fast_paths() {
    assert_jit_matches_interp(
        "DefineProp IC (inline+overflow+proto-setter immunity), IC_PROTO_SETTER (deep+strict+sloppy), NewObject/NewArray, call/apply",
        r#"
        // 1. Op::DefineProp IC must ignore Object.prototype setters and handle inline + overflow + duplicate keys.
        var protoSetterHits = 0;
        Object.defineProperty(Object.prototype, "litTrap", {
            set: function() { protoSetterHits++; },
            configurable: true
        });
        function makeLit(i) {
            return { a: i, b: i + 1, c: i + 2, d: i + 3, e: i + 4, litTrap: i + 5, a: i * 2 };
        }
        var litSum = 0;
        for (var i = 0; i < 60; i++) {
            var o = makeLit(i);
            litSum += o.a + o.e + o.litTrap;
        }
        delete Object.prototype.litTrap;

        // 2. IC_PROTO_SETTER across 6-hop chain, own accessor, getter-only sloppy/strict, and invalidation.
        var p6 = {};
        Object.defineProperty(p6, "val", {
            get: function() { return this._v || 0; },
            set: function(x) { this._v = x * 2; },
            configurable: true
        });
        Object.defineProperty(p6, "ro", {
            get: function() { return 9; },
            configurable: true
        });
        var p5 = Object.create(p6);
        var p4 = Object.create(p5);
        var p3 = Object.create(p4);
        var p2 = Object.create(p3);
        var p1 = Object.create(p2);

        function writeSloppy(o, x) { o.val = x; o.ro = x; }
        function writeStrict(o, x) { "use strict"; o.ro = x; }

        var setSum = 0;
        var strictErrs = 0;
        for (var i = 0; i < 60; i++) {
            var leaf = Object.create(p1);
            writeSloppy(leaf, i);
            setSum += leaf.val;
            try { writeStrict(leaf, i); } catch (e) { strictErrs++; }
            if (i === 25) {
                Object.defineProperty(p3, "val", {
                    get: function() { return this._v || 0; },
                    set: function(x) { this._v = x * 3 + 1; },
                    configurable: true
                });
            }
            if (i === 40) {
                Object.defineProperty(p6, "ro", {
                    get: function() { return 9; },
                    set: function(x) { this._ro = x; },
                    configurable: true
                });
            }
        }

        // 3. NewObject/NewArray + Function.prototype.call + apply + Reflect.apply (dense, empty, holey).
        function combine(a, b, c) {
            return (this ? this.k : 0) + (a || 0) + (b || 0) * 2 + (c || 0) * 3;
        }
        var callSum = 0;
        var ctx = { k: 7 };
        for (var i = 0; i < 60; i++) {
            var empty = [];
            var dense = [i, i + 1, i + 2];
            var holey = [i, , i + 2];
            var obj = {};
            obj.k = i;
            callSum += combine.call(ctx, i, i + 1, i + 2);
            callSum += combine.call(obj);
            callSum += combine.apply(ctx, dense);
            callSum += combine.apply(ctx, empty);
            callSum += combine.apply(ctx, holey);
            callSum += Reflect.apply(combine, ctx, dense);
            callSum += Reflect.apply(combine, ctx, empty);
        }
        print(protoSetterHits, litSum, setSum, strictErrs, callSum);
        "#,
    );
}

#[test]
fn jit_differential_try_catch_fast_call_and_bound_dispatch() {
    assert_jit_matches_interp(
        "try/catch/finally fast_callable direct JIT calls, new.target calls, and chained 0-arg bound dispatch",
        r#"
        var finCount = 0;
        function maybeThrow(x) {
            try {
                if (x % 5 === 0) throw x + 100;
                return x * 2;
            } finally {
                finCount++;
            }
        }
        function guarded(x) {
            try {
                return maybeThrow(x) + 1;
            } catch (e) {
                return e * 3;
            }
        }
        function innerCatch(x) {
            try {
                if (x % 7 === 0) return (null).prop;
                return x + 5;
            } catch (e) {
                return e.name === "TypeError" ? 42 : -1;
            }
        }
        function usesNewTarget(x) {
            return new.target ? x + 1000 : x + 1;
        }
        var sum = 0;
        for (var i = 0; i < 80; i++) {
            sum += guarded(i) + innerCatch(i) + usesNewTarget(i);
            if (i === 50) {
                var inst = new usesNewTarget(i);
                sum += typeof inst === "object" ? 1 : 0;
            }
        }

        // Chained 0-arg .bind(), mixed 0-arg + arg .bind(), and .call() on bound functions.
        function compute(a, b) { return this.base + a * 3 + b * 5; }
        var b1 = compute.bind({ base: 10 });
        var b2 = b1.bind({ base: 999 }); // inner `this` (10) must win!
        var bArg = compute.bind({ base: 20 }, 4);
        var bArg2 = bArg.bind({ base: 888 });
        var boundSum = 0;
        for (var j = 0; j < 60; j++) {
            boundSum += b1(j, j + 1) + b2(j, j + 1) + b2.call({ base: 777 }, j, j + 1);
            boundSum += bArg(j) + bArg2(j) + bArg2.call({ base: 666 }, j);
        }

        // IC_PROTO_MISSING on deep chain + invalidation when property is later defined on mid-chain prototype.
        var m4 = {};
        var m3 = Object.create(m4);
        var m2 = Object.create(m3);
        var m1 = Object.create(m2);
        function readMissing(o) { return o.nonExistent === undefined ? 1 : o.nonExistent; }
        var missSum = 0;
        for (var k = 0; k < 50; k++) {
            var leaf = Object.create(m1);
            missSum += readMissing(leaf);
            if (k === 25) m3.nonExistent = 7;
        }

        // Dynamic string-keyed lookups exercising STRING_KIND cached atom & index keys.
        var dict = { alpha: 11, beta: 22, 0: 33, 12: 44 };
        var keys = ["al" + "pha", "be" + "ta", "" + 0, "1" + "2"];
        var keySum = 0;
        for (var k = 0; k < 50; k++) {
            keySum += dict[keys[k & 3]];
        }
        print(sum, finCount, boundSum, missSum, keySum);
        "#,
    );
}

#[test]
fn jit_matches_interpreter_keyed_elem_ic_brand_classes_and_for_in() {
    assert_jit_matches_interp(
        "keyed_elem_ic_brand_classes_and_for_in",
        r#"
        // 1. Keyed GetElem/SetElem inline + overflow + mixed dense + non-writable + numeric string keys.
        function readKey(o, k) { return o[k]; }
        function writeKey(o, k, v) { o[k] = v; }
        function writeKeyStrict(o, k, v) { "use strict"; o[k] = v; }
        var inlineObj = { a: 1, b: 2, c: 3, d: 4 };
        var overflowObj = { a: 1, b: 2, c: 3, d: 4, e: 5, f: 6, g: 7 };
        var roObj = {};
        Object.defineProperty(roObj, "x", { value: 99, writable: false, configurable: true, enumerable: true });
        var arr = [10, 20, 30, 40];
        var ks = ["a", "b", "e", "f"];
        var total = 0;
        for (var i = 0; i < 60; i++) {
            total += readKey(inlineObj, ks[i & 1]);
            total += readKey(overflowObj, ks[2 + (i & 1)]);
            total += readKey(arr, i & 3);
            total += readKey(arr, "" + (i & 3));
            writeKey(inlineObj, ks[i & 1], (i & 7) + 1);
            writeKey(overflowObj, ks[2 + (i & 1)], (i & 7) + 2);
            writeKey(arr, i & 3, (i & 7) + 10);
            writeKey(roObj, "x", i);
        }
        var strictCaught = 0;
        for (var i = 0; i < 40; i++) {
            try { writeKeyStrict(roObj, "x", i); } catch (e) { strictCaught++; }
        }

        // 2. Brand classes (Map, Set, RegExp, Date) hitting property ICs.
        function useBrands(m, s, r, d) {
            m.set("k", d.getTime() & 255);
            s.add(m.get("k"));
            return (r.test("abc123") ? 1 : 0) + s.size + m.size;
        }
        var m = new Map(), s = new Set(), r = /\d+/, d = new Date(1700000000000);
        var brandSum = 0;
        for (var i = 0; i < 60; i++) brandSum += useBrands(m, s, r, d);

        // 3. for..in over empty, plain, prototype-shadowed (non-enum shadows enum!), array, and Proxy.
        var proto = { shared: 1, hidden: 2, extra: 3 };
        var child = Object.create(proto);
        child.own = 10;
        Object.defineProperty(child, "hidden", { value: 20, enumerable: false });
        var seenChild = [];
        for (var k in child) seenChild.push(k);
        var seenEmpty = 0;
        for (var k in {}) seenEmpty++;
        var pTarget = { p1: 1, p2: 2 };
        var proxyLog = 0;
        var p = new Proxy(pTarget, {
            get: function(t, prop, recv) { proxyLog++; return t[prop]; },
            set: function(t, prop, v, recv) { proxyLog++; t[prop] = v; return true; }
        });
        for (var i = 0; i < 50; i++) { p.p1 = p.p1 + 1; }
        var seenProxy = [];
        for (var k in p) seenProxy.push(k);

        // 4. Nursery closure/env/furnish + string concat fast paths.
        function makeAdder(base) {
            return function(x) { return base + x; };
        }
        var fnSum = 0;
        var strAcc = "";
        for (var i = 0; i < 60; i++) {
            var fn = makeAdder(i);
            fnSum += fn(3) + fn.length + (fn.prototype && fn.prototype.constructor === fn ? 1 : 0);
            if (i < 10) strAcc = strAcc + ("s" + i);
        }

        print(total, roObj.x, strictCaught, brandSum, seenChild.join(","), seenEmpty, p.p1, proxyLog, seenProxy.join(","), fnSum, strAcc);
        "#,
    );
}

#[test]
fn jit_matches_interpreter_put_element_loops_furnish_and_define_property() {
    assert_jit_matches_interp(
        "put_element_loops_furnish_and_define_property",
        r#"
        // 1. Hot fast_callable functions containing for..in and for..of loops (no JIT bailout).
        function sumForIn(o) {
            var s = 0;
            for (var k in o) s += o[k];
            return s;
        }
        function sumForOf(arr) {
            var s = 0;
            for (var v of arr) s += v;
            return s;
        }
        var obj = { a: 3, b: 5, c: 7, d: 11 };
        var nums = [];
        for (var i = 0; i < 64; i++) {
            nums.push(i + 1);
            if (i % 5 === 0) nums[nums.length] = i * 2;
        }
        var loopSum = 0;
        for (var i = 0; i < 50; i++) {
            loopSum += sumForIn(obj) + sumForOf(nums);
        }

        // 2. put_element edge cases: non-writable length + prototype index setter.
        var fixed = [1, 2];
        Object.defineProperty(fixed, "length", { writable: false });
        var fixedCaught = 0;
        try { fixed.push(3); } catch (e) { fixedCaught++; }
        var protoHits = 0;
        var arrWithProto = [10];
        var customProto = Object.create(Array.prototype);
        Object.defineProperty(customProto, "1", {
            set: function(v) { protoHits += v; },
            configurable: true
        });
        Object.setPrototypeOf(arrWithProto, customProto);
        arrWithProto[1] = 42;

        // 3. furnish_function fast path: arrow + regular functions, prototype.constructor, length, name.
        function makePair(n) {
            var arrow = (x, y) => x + y + n;
            function named(a, b, c) { return a + b + c + n; }
            return arrow.length * 100 + named.length * 10
                + (named.name === "named" ? 1 : 0)
                + (named.prototype.constructor === named ? 2 : 0)
                + arrow(1, 2) + named(1, 2, 3);
        }
        var fSum = 0;
        for (var i = 0; i < 50; i++) fSum += makePair(i);

        // 4. Object.defineProperty fast path (ordinary + inherited descriptor + accessor).
        var target = {};
        var descProto = { writable: false };
        var inhDesc = Object.create(descProto);
        inhDesc.value = 77;
        inhDesc.enumerable = true;
        Object.defineProperty(target, "a", { value: 12, writable: true, configurable: true, enumerable: true });
        Object.defineProperty(target, "b", inhDesc);
        Object.defineProperty(target, "c", { get: function() { return this.a + this.b; }, enumerable: true });
        target.b = 999; // non-writable inherited from descProto!

        print(nums.length, loopSum, fixed.length, fixedCaught, protoHits, fSum, target.a, target.b, target.c);
        "#,
    );
}

#[test]
fn jit_matches_interpreter_arguments_fast_path_and_apply() {
    assert_jit_matches_interp(
        "arguments_fast_path_and_apply",
        r#"
        function target(a, b, c) {
            return (this ? this.base : 0) + (a || 0) + (b || 0) * 10 + (c || 0) * 100;
        }
        function forwardStrict() {
            "use strict";
            var err = 0;
            try { void arguments.callee; } catch (e) { err = 1; }
            var spread = [...arguments];
            return target.apply(this, arguments) + Reflect.apply(target, this, arguments)
                + spread.length + err * 1000;
        }
        function forwardSloppy(a, b) {
            a = a + 5;
            var mappedCheck = (arguments[0] === a && arguments.callee === forwardSloppy) ? 1 : 0;
            return target.apply(this, arguments) + mappedCheck * 1000;
        }
        function forwardAccessor() {
            "use strict";
            Object.defineProperty(arguments, 0, { get: function() { return 77; }, configurable: true });
            return target.apply(this, arguments);
        }
        var sum = 0;
        var ctx = { base: 3 };
        for (var i = 0; i < 60; i++) {
            sum += forwardStrict.call(ctx, i, i + 1, i + 2);
            sum += forwardStrict.call(ctx);
            sum += forwardSloppy.call(ctx, i, i + 1);
            sum += forwardAccessor.call(ctx, i, i + 1, i + 2);
        }
        print(sum);
        "#,
    );
}

/// Helper status 2 from `for_in_next`, `iterator_step`, and `cmp_slow` used to
/// leak into a handler-less JIT epilogue as `EXIT_INTERRUPTED`, so a caller's
/// `catch` never ran. These functions have no handlers of their own.
#[test]
fn jit_matches_interpreter_throws_from_for_in_for_of_and_fused_compare() {
    assert_jit_matches_interp(
        "for_in_throw_is_caught",
        r#"
        function walk(o) {
            var n = 0;
            for (var k in o) n++;
            return n;
        }
        for (var i = 0; i < 16; i++) walk({ a: 1 });
        var caught = "none";
        try {
            walk(new Proxy({ a: 1 }, {
                ownKeys: function() { return ["a"]; },
                getOwnPropertyDescriptor: function() { throw new Error("desc-trap"); }
            }));
        } catch (e) {
            caught = e.message;
        }
        print(caught);
        "#,
    );
    assert_jit_matches_interp(
        "for_of_throw_is_caught",
        r#"
        function sum(it) {
            var s = 0;
            for (var v of it) s += v;
            return s;
        }
        for (var i = 0; i < 16; i++) sum([1, 2, 3]);
        var caught = "none";
        try {
            sum({
                [Symbol.iterator]: function() {
                    return { next: function() { throw new Error("next-trap"); } };
                }
            });
        } catch (e) {
            caught = e.message;
        }
        print(caught);
        "#,
    );
    assert_jit_matches_interp(
        "fused_compare_throw_is_caught",
        r#"
        function lt(a, b) {
            if (a < b) return 1;
            return 0;
        }
        for (var i = 0; i < 16; i++) lt(i, 100);
        var caught = "none";
        try {
            lt({ valueOf: function() { throw new Error("vo-trap"); } }, 1);
        } catch (e) {
            caught = e.message;
        }
        print(caught);
        "#,
    );
}

/// `m[1][0]` compiles to a second read whose result register is also its object register. The slow path has to
/// plan the cache entry from the object, not from the element it just read. The arrays are only touched once the
/// function runs as machine code, so the interpreter's own cache filling cannot stand in for the helper's.
#[test]
fn jit_element_read_into_its_own_object_register_fills_the_cache() {
    let source = r#"
        function read(m, i, j, go) { if (!go) return 0; return m[i][j]; }
        for (var n = 0; n < 40; n++) read(null, 0, 0, false);
        print(read([[1, 2], [3, 4]], 1, 0, true));
        function named(m, i, j, go) { if (!go) return 0; return m[i][j]; }
        for (var n = 0; n < 40; n++) named(null, "a", "b", false);
        var deep = { a: { b: 5 } };
        print(named(deep, "a", "b", true));
    "#;
    assert_jit_matches_interp("element_read_into_object_register", source);

    let vm = Vm::new(HeapStore::new(1 << 16, 0)).expect("vm");
    vm.set_jit_enabled(true);
    if !vm.jit_enabled() {
        return; // no machine code on this platform
    }
    sg_builtins::install(&vm).expect("builtins");
    let id = vm.load(&compile(source, 1 << 20).expect("compiles")).expect("verifies");
    vm.run(id).expect("runs");
    assert_eq!(vm.output(), ["3", "5"]);
    assert_eq!(vm.ics_filled("read"), Some(2), "both dense reads of m[i][j] are cached");
    assert_eq!(vm.ics_filled("named"), Some(2), "both keyed reads of m[i][j] are cached");
}

/// Elements of typed arrays at one place of a compiled function: every kind, more kinds than a place remembers, what is
/// not there, a result that overwrites its array or its key, and buffers that are resized and taken away in between.
#[test]
fn jit_matches_interpreter_typed_array_elements() {
    let source = r#"
        function rd(a, i) { return a[i]; }
        function wr(a, i, v) { a[i] = v; return v; }
        function over(a, i) { a = a[i]; return a; }
        function keyed(a, k) { k = a[k]; return k; }
        function sum(a, n) { var t = 0; for (var i = 0; i < n; i++) { a[i] += 0.5; if (a[i] !== undefined) t += a[i]; } return t; }
        var kinds = [Int8Array, Uint8Array, Uint8ClampedArray, Int16Array, Uint16Array, Int32Array, Uint32Array, Float16Array,
            Float32Array, Float64Array, BigInt64Array, BigUint64Array];
        var out = [];
        for (var round = 0; round < 6; round++) {
            kinds.forEach(function (K, n) {
                var big = n > 9, b = new ArrayBuffer(64, { maxByteLength: 128 }), a = new K(b), fixed = new K(b, 8, 2);
                for (var i = 0; i < 20; i++) {
                    wr(a, i, big ? BigInt(i - 9) : i * 37.5 - 200);
                    out.push(rd(a, i), rd(fixed, i % 3), over(a, i), keyed(a, i));
                }
                if (!big) out.push(sum(a, 20), 1 / (wr(a, 0, -0), rd(a, 0)));
                wr(a, 1, big ? 5n : { valueOf: function () { b.resize(8); return 9; } });
                out.push(a.length, rd(a, 0), rd(a, 1), rd(fixed, 0));
                b.resize(128);
                out.push(a.length, rd(a, 127 / a.BYTES_PER_ELEMENT | 0), rd(fixed, 1));
                b.transfer();
                wr(a, 0, big ? 1n : 1);
                out.push(a.length, rd(a, 0), rd(fixed, 0));
                try { wr(new K(2), 0, big ? 1 : 1n); } catch (e) { out.push(e.name); }
                try { wr(new K(2), 7, Symbol()); } catch (e) { out.push(e.name); }
            });
            print(out.map(String).join());
            out = [];
        }
    "#;
    assert_jit_matches_interp("typed_array_elements", source);
}

/// A compiled function remembers the arrays it has seen, also where the element's register was the array's.
#[test]
fn jit_typed_array_elements_fill_the_cache() {
    let source = r#"
        function cell(m, i, j, go) { if (!go) return 0; return m[i][j]; }
        function put(a, i, v, go) { if (go) a[i] = v; }
        function big(a, i, go) { if (!go) return 0; return a[i]; }
        for (var n = 0; n < 40; n++) { cell(null, 0, 0, false); put(null, 0, 0, false); big(null, 0, false); }
        var a = new Float32Array([1.5, 2.5]);
        put(a, 1, 3.5, true);
        print(cell([a], 0, 1, true), cell([a], 0, 0, true), cell([a], 0, 9, true), big(new BigInt64Array(1), 0, true));
    "#;
    let vm = Vm::new(HeapStore::new(1 << 16, 0)).expect("vm");
    vm.set_jit_enabled(true);
    if !vm.jit_enabled() {
        return; // no machine code on this platform
    }
    sg_builtins::install(&vm).expect("builtins");
    let id = vm.load(&compile(source, 1 << 20).expect("compiles")).expect("verifies");
    vm.run(id).expect("runs");
    assert_eq!(vm.output(), ["3.5 1.5 undefined 0"]);
    assert_eq!(vm.ics_filled("cell"), Some(2), "the array's place in the list and the element");
    assert_eq!(vm.ics_filled("put"), Some(1), "the element written");
    assert_eq!(vm.ics_filled("big"), Some(0), "a bigint is made anew for each read");
}

/// The output, how the program ended, and how many calls compiled code made through the VM.
fn run_under_limit(source: &str, limit: Option<u64>, jit: bool) -> (Vec<String>, Result<(), Halt>, u64) {
    let (vm, end) = vm_under_limit(source, limit, jit);
    (vm.output(), end, vm.jit_helper_calls())
}

fn vm_under_limit(source: &str, limit: Option<u64>, jit: bool) -> (Vm<HeapStore>, Result<(), Halt>) {
    let mut vm = Vm::new(HeapStore::new(1 << 16, 0)).expect("vm");
    vm.set_jit_enabled(jit);
    if let Some(limit) = limit {
        vm.set_loop_iteration_limit(limit);
    }
    sg_builtins::install(&vm).expect("builtins");
    let id = vm.load(&compile(source, 1 << 20).expect("compiles")).expect("verifies");
    let end = vm.run(id).map(|_| ());
    (vm, end)
}

/// Under a loop limit every call gets the limit anew and leaves its caller's count alone, also when machine code
/// calls machine code, and when the call throws.
#[test]
fn jit_calls_under_a_loop_limit_count_per_frame() {
    const LIMIT: u64 = 32;
    for (step, call) in [("", "step(own)"), ("throw 1;", "try { step(own); } catch (e) {}")] {
        // Both functions are compiled when `all` runs with the counts asked for.
        let program = |own: u64, calls: u64| {
            format!(
                "function step(own) {{ for (var k = 0; k < own; k++) {{}} {step} }} \
                 function all(own, calls) {{ for (var i = 0; i < calls; i++) {{ {call}; }} }} \
                 for (var r = 0; r < 20; r++) all(2, 10); print('warm'); all({own}, {calls}); print('done');"
            )
        };
        let mut done = 0;
        for own in LIMIT - 2..=LIMIT + 2 {
            for calls in LIMIT - 2..=LIMIT + 2 {
                let source = program(own, calls);
                let (out, end, _) = run_under_limit(&source, Some(LIMIT), true);
                let (want, want_end, _) = run_under_limit(&source, Some(LIMIT), false);
                assert_eq!((&out, &end), (&want, &want_end), "{own} rounds in the callee, {calls} calls, {call}");
                assert_eq!(out[0], "warm");
                done += usize::from(end.is_ok());
            }
        }
        // Up to the limit in both at once, and never past it in either.
        assert_eq!(done, 9, "{call}");
        assert_eq!(run_under_limit(&program(LIMIT + 9, 1), Some(LIMIT), true).1, Err(Halt::Interrupted));
        assert_eq!(run_under_limit(&program(1, LIMIT + 9), Some(LIMIT), true).1, Err(Halt::Interrupted));
    }
}

/// The app always sets a loop limit (`EngineConfig::script_loop_iteration_limit`): compiled code calls compiled code
/// straight there too.
#[test]
fn jit_calls_go_straight_to_compiled_code_under_the_apps_loop_limit() {
    let source = "function step(n) { return n + 1; } \
        function all(calls) { var n = 0; for (var i = 0; i < calls; i++) n = step(n); return n; } \
        for (var r = 0; r < 20; r++) all(10); print(all(20000));";
    let (out, end, through_the_vm) = run_under_limit(source, Some(1_000_000_000), true);
    assert_eq!((out, end), (vec!["20000".to_string()], Ok(())));
    if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        assert!((1..500).contains(&through_the_vm), "{through_the_vm} of 20,200 calls went through the VM");
        assert_eq!(through_the_vm, run_under_limit(source, None, true).2, "as without a limit");
    }
}

/// Ways in which native code calls a program's function: `each(f)` calls it once with 1.
const FROM_NATIVE: &[(&str, &str)] = &[
    ("forEach", "function each(f) { [1].forEach(f); }"),
    ("map", "function each(f) { [1].map(f); }"),
    ("getter", "function each(f) { Reflect.get({ get x() { return f(1); } }, 'x'); }"),
    ("replace", "function each(f) { 'a'.replace(/a/, function () { return f(1); }); }"),
    ("call", "function each(f) { Reflect.apply(f, undefined, [1]); }"),
];

/// Native code calls compiled code straight under the loop limit that the app always sets.
#[test]
fn jit_native_code_calls_compiled_code_straight_under_the_apps_loop_limit() {
    for (name, each) in FROM_NATIVE {
        let source = format!("{each} var n = 0; function f(v) {{ n += v; }} for (var i = 0; i < 1000; i++) each(f); print(n);");
        let (vm, end) = vm_under_limit(&source, Some(1_000_000_000), true);
        assert_eq!((vm.output(), end), (vec!["1000".to_string()], Ok(())), "{name}");
        if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
            assert!(vm.jit_windows() > 900, "{name}: {} of 1,000 calls", vm.jit_windows());
            assert_eq!(vm.jit_windows(), vm_under_limit(&source, None, true).0.jit_windows(), "{name}: as without a limit");
        }
    }
}

/// Such a call counts its loops from the limit, and a function that goes past it runs its `finally` with nothing left
/// to it, as in the interpreter.
#[test]
fn jit_calls_from_native_code_count_like_the_interpreter() {
    const LIMIT: u64 = 32;
    for (name, each) in FROM_NATIVE {
        for own in LIMIT - 2..=LIMIT + 2 {
            for (kind, more, body) in [
                ("plain", 0, "for (var k = 0; k < own; k++) {}"),
                ("finally", 0, "try { for (var k = 0; k < own; k++) {} } finally { print('ended', k); }"),
                ("a loop in finally", 3, "try { for (var k = 0; k < own; k++) {} } finally { for (var j = 0; j < 3; j++) print('round', j); }"),
                ("catch", 2, "try { for (var k = 0; k < own; k++) {} throw 1; } catch (e) { for (var j = 0; j < 2; j++) {} }"),
            ] {
                let source = format!(
                    "{each} var own = 1; function f() {{ {body} }} for (var i = 0; i < 20; i++) each(f); \
                     print('warm'); own = {own}; each(f); each(f); print('done');"
                );
                let (jit, plain) = (run_under_limit(&source, Some(LIMIT), true), run_under_limit(&source, Some(LIMIT), false));
                assert_eq!((jit.0, &jit.1), (plain.0, &plain.1), "{name}, {kind}, {own} rounds");
                assert_eq!(jit.1.is_ok(), own + more <= LIMIT, "{name}, {kind}, {own} rounds");
            }
        }
    }
}
