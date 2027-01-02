//! Differential tests (interpreter vs JIT vs GC-stress) for the dense array fast paths:
//! - Cached clean-prototype Array append (`a[i] = v`), `Array.prototype.push`, and `Array.prototype.pop`

use sg_bytecode::compile;
use sg_store::HeapStore;
use sg_vm::{Halt, Vm};

fn run_mode(source: &str, jit: bool, gc_stress: u32) -> (Vec<String>, Result<(), String>) {
    let main = compile(source, 1 << 20).expect("compile");
    let vm = Vm::new(HeapStore::new(1 << 16, gc_stress)).expect("vm");
    vm.set_jit_enabled(jit);
    sg_builtins::install(&vm).expect("builtins");
    let id = vm.load(&main).expect("load");
    let end = match vm.run(id) {
        Ok(_) => Ok(()),
        Err(Halt::Throw) => Err(vm.thrown_name().unwrap_or_else(|| "Uncaught".into())),
        Err(Halt::Interrupted) => Err("Interrupted".into()),
        Err(Halt::Unsupported(m)) => Err(format!("Unsupported:{m}")),
    };
    (vm.output(), end)
}

fn assert_same(source: &str) {
    let interp = run_mode(source, false, 0);
    assert!(interp.1.is_ok(), "unexpected error: {:?}", interp);
    let interp_gc = run_mode(source, false, 31);
    let jit = run_mode(source, true, 0);
    let jit_gc = run_mode(source, true, 31);
    assert_eq!(interp, interp_gc, "interpreter vs interpreter+GC-stress mismatch:\n{source}");
    assert_eq!(interp, jit, "interpreter vs JIT mismatch:\n{source}");
    assert_eq!(interp, jit_gc, "interpreter vs JIT+GC-stress mismatch:\n{source}");
}

#[test]
fn array_append_push_pop_hot_and_gc_stress() {
    assert_same(
        r#"
        function run(n) {
            var a = [];
            for (var i = 0; i < n; i++) a[i] = i * 2 + 1;
            var sum = 0;
            for (var i = 0; i < n; i++) sum += a[i];
            var b = [];
            for (var i = 0; i < n; i++) {
                var len = b.push({ v: i });
                if (len !== i + 1) throw new Error("bad push len");
            }
            var popped = 0;
            for (var i = n - 1; i >= 0; i--) {
                var x = b.pop();
                if (x.v !== i) throw new Error("bad pop " + x.v + " vs " + i);
                popped += x.v;
            }
            var emptyPop = b.pop();
            return sum + "|" + popped + "|" + b.length + "|" + String(emptyPop);
        }
        var out = [];
        for (var k = 0; k < 25; k++) out.push(run(120));
        print(out[0] + "::" + out[24]);
        "#,
    );
}

#[test]
fn array_append_push_invalidates_on_array_and_object_prototype_mutations() {
    assert_same(
        r#"
        function appendLoop(arr, start, end) {
            for (var i = start; i < end; i++) arr[i] = i + 10;
            return arr.length;
        }
        function pushLoop(arr, n) {
            for (var i = 0; i < n; i++) arr.push(i + 100);
            return arr.length;
        }
        var log = "";
        function note(s) { log += (log.length ? "," : "") + s; }
        // Warm both functions past JIT threshold.
        for (var w = 0; w < 30; w++) {
            appendLoop([], 0, 8);
            pushLoop([], 8);
        }
        // Install setter on Array.prototype[3]
        Object.defineProperty(Array.prototype, 3, {
            configurable: true,
            set: function(v) { note("ap3:" + v); }
        });
        var a1 = [];
        appendLoop(a1, 0, 5);
        var a2 = [];
        pushLoop(a2, 5);
        delete Array.prototype[3];

        // Install setter on Object.prototype[2]
        Object.defineProperty(Object.prototype, 2, {
            configurable: true,
            set: function(v) { note("op2:" + v); }
        });
        var a3 = [];
        appendLoop(a3, 0, 4);
        var a4 = [];
        pushLoop(a4, 4);
        delete Object.prototype[2];

        // Plain data element on Array.prototype[1] via SetElem
        Array.prototype[1] = 777;
        var a5 = [];
        a5.length = 2;
        var inherited = a5.pop();
        delete Array.prototype[1];

        // Custom prototype chain
        var cp = Object.create(Array.prototype);
        Object.defineProperty(cp, 1, { set: function(v) { note("cp1:" + v); } });
        var a6 = [];
        Object.setPrototypeOf(a6, cp);
        appendLoop(a6, 0, 3);
        pushLoop(a6, 2);

        print(log + "|" + inherited + "|" + a1.length + "," + a2.length + "," + a3.length + "," + a4.length);
        "#,
    );
}

#[test]
fn array_pop_and_push_respect_holes_nonwritable_length_seal_freeze_and_arraylikes() {
    assert_same(
        r#"
        function popOnce(a) { return a.pop(); }
        function pushOnce(a, v) { return a.push(v); }
        for (var w = 0; w < 30; w++) {
            var tmp = [1, 2];
            pushOnce(tmp, 3);
            popOnce(tmp);
        }
        var res = [];
        // Sparse hole at tail falls back to prototype
        Array.prototype[4] = "proto4";
        var sp = [1, 2];
        sp.length = 5;
        res.push(popOnce(sp) + ":" + sp.length);
        delete Array.prototype[4];

        // Non-writable length
        var nw = [10, 20];
        Object.defineProperty(nw, "length", { writable: false });
        try { popOnce(nw); res.push("no-throw-pop"); } catch (e) { res.push(e.name + ":" + nw.length); }
        try { pushOnce(nw, 30); res.push("no-throw-push"); } catch (e) { res.push(e.name + ":" + nw.length); }

        // Sealed array: pop must throw TypeError (element non-configurable)
        var sl = Object.seal([1, 2]);
        try { popOnce(sl); res.push("no-throw-seal-pop"); } catch (e) { res.push(e.name + ":" + sl.length); }
        try { pushOnce(sl, 3); res.push("no-throw-seal-push"); } catch (e) { res.push(e.name + ":" + sl.length); }

        // Frozen empty array: pop throws TypeError (length non-writable)
        var fr = Object.freeze([]);
        try { popOnce(fr); res.push("no-throw-fr-pop"); } catch (e) { res.push(e.name); }

        // Non-configurable last element only
        var nc = [1, 2];
        Object.defineProperty(nc, 1, { configurable: false });
        try { popOnce(nc); res.push("no-throw-nc"); } catch (e) { res.push(e.name + ":" + nc[1]); }

        // Array-like object
        var al = { 0: "a", 1: "b", length: 2 };
        res.push(Array.prototype.pop.call(al) + ":" + al.length);
        res.push(Array.prototype.push.call(al, "c") + ":" + al[1]);
        print(res.join("|"));
        "#,
    );
}

/// An index write to a primitive, after arrays have taken the short way. A string that has named a property has a
/// header word of its own, whatever that word looks like to a reader of classes.
#[test]
fn index_writes_to_primitives_stay_off_the_array_short_way() {
    assert_same(
        r#"
        function write(o, i, v) { o[i] = v; return o[i]; }
        for (var w = 0; w < 40; w++) write([], 0, w);
        var keys = {}, out = [];
        for (var n = 0; n < 40; n++) {
            var s = "" + n + "";
            keys[s] = n;
            for (var i = 0; i < 4; i++) write(s, i, "x");
            var name = "k" + n;
            keys[name] = n;
            write(name, name.length, "x");
        }
        out.push(write("abc", 3, 1), write("abc", 0, 1), write(5, 0, 1), write(true, 0, 1), write(1n, 0, 1),
            write(Symbol("s"), 0, 1));
        try { write(null, 0, 1); } catch (e) { out.push(e.name); }
        try { write(undefined, 0, 1); } catch (e) { out.push(e.name); }
        print(out.join("|"));
        "#,
    );
}

#[test]
fn a_second_realm_keeps_its_own_clean_prototype() {
    let vm = Vm::new(HeapStore::new(1 << 16, 0)).expect("vm");
    sg_builtins::install(&vm).expect("builtins");
    let other = vm.new_realm().expect("realm");
    vm.with_realm(other, || sg_builtins::install(&vm)).expect("builtins");
    {
        let cx = vm.scope();
        let global = cx.at(sg_vm::intrinsic::GLOBAL);
        let theirs = cx.realm_global(other).expect("global");
        cx.define(global, cx.key("frame").expect("key"), theirs, sg_vm::Attrs::DATA).expect("define");
    }
    let source = "function app(a) { for (var i = 0; i < 3; i++) a[i] = i; return a.join(); }\
        var F = frame.Array, out = [];\
        for (var w = 0; w < 40; w++) { app([]); app(F()); }\
        Object.defineProperty(F.prototype, 1, {set: function (v) { out.push('theirs ' + v); }, configurable: true});\
        out.push(app([]), app(F()), app([]));\
        Object.defineProperty(Array.prototype, 2, {set: function (v) { out.push('ours ' + v); }, configurable: true});\
        delete F.prototype[1];\
        out.push(app(F()), app([]));\
        print(out.join('|'));";
    let script = vm.load(&compile(source, 1 << 20).expect("compile")).expect("load");
    vm.run(script).expect("run");
    assert_eq!(vm.output(), ["theirs 1|0,1,2|0,,2|0,1,2|ours 2|0,1,2|0,1"]);
}
