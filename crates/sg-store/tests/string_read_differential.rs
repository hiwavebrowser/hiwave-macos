//! The cached reads of a primitive string's properties, in the interpreter, in machine code and with a collection at
//! every 31st allocation.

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
    assert!(interp.1.is_ok(), "unexpected error: {interp:?}");
    assert_eq!(interp, run_mode(source, false, 31), "interpreter with GC stress:\n{source}");
    assert_eq!(interp, run_mode(source, true, 0), "machine code:\n{source}");
    assert_eq!(interp, run_mode(source, true, 31), "machine code with GC stress:\n{source}");
}

#[test]
fn methods_are_read_again_after_string_prototype_changes() {
    assert_same(
        r#"
        function read(s) { var n = 0; for (var i = 0; i < 40; i++) n = n + s.charCodeAt(0) + s.length; return n; }
        function has(s) { var r; for (var i = 0; i < 40; i++) r = s.hasOwnProperty("0"); return r; }
        var out = [read("ab"), has("ab")];
        var own = String.prototype.charCodeAt;
        String.prototype.charCodeAt = function () { return 1000; };
        out.push(read("ab"));
        var hits = 0;
        Object.defineProperty(String.prototype, "charCodeAt", { configurable: true, get: function () { hits++; return function () { return 7; }; } });
        out.push(read("ab"), hits);
        delete String.prototype.charCodeAt;
        Object.prototype.charCodeAt = function () { return 5; };
        out.push(read("ab"));
        String.prototype.charCodeAt = own;
        delete Object.prototype.charCodeAt;
        out.push(read("ab"));
        String.prototype.hasOwnProperty = function (k) { return "shadow " + k; };
        out.push(has("ab"));
        delete String.prototype.hasOwnProperty;
        out.push(has("ab"));
        Object.setPrototypeOf(String.prototype, { hasOwnProperty: function () { return "other prototype"; } });
        out.push(has("ab"));
        Object.setPrototypeOf(String.prototype, Object.prototype);
        for (var k = 0; k < 40; k++) String.prototype["extra" + k] = k;
        var late;
        for (var i = 0; i < 40; i++) late = "".extra39;
        out.push(late);
        String.prototype.extra39 = "changed";
        for (var j = 0; j < 40; j++) late = "".extra39;
        out.push(late);
        print(out.join("|"));
        "#,
    );
}

#[test]
fn one_site_takes_strings_objects_and_string_prototype_itself() {
    assert_same(
        r#"
        function read(x) { return x.slice; }
        var receivers = ["s", { slice: "plain" }, String.prototype, new String("w"), 5, true, [1]];
        var out = [];
        for (var round = 0; round < 40; round++) {
            var seen = [];
            for (var i = 0; i < receivers.length; i++) seen.push(typeof read(receivers[i]));
            if (round === 0 || round === 39) out.push(seen.join());
        }
        print(out.join("|"));
        "#,
    );
}

#[test]
fn a_computed_key_is_not_answered_by_an_entry_for_another_name() {
    assert_same(
        r#"
        var keys = ["length", "charAt", "x"], receivers = ["abc", { length: 9, charAt: "own", x: 1 }];
        String.prototype.x = "from the prototype";
        var out = [];
        for (var round = 0; round < 40; round++) {
            var seen = [];
            for (var i = 0; i < 6; i++) seen.push(String(receivers[i % 2][keys[i % 3]]).slice(0, 4));
            if (round === 0 || round === 39) out.push(seen.join());
        }
        print(out.join("|"));
        "#,
    );
}

#[test]
fn a_getter_on_string_prototype_sees_this_as_its_own_mode_says() {
    assert_same(
        r#"
        function read(s) { return s.tag; } function sloppy() { var r; for (var i = 0; i < 40; i++) r = read('a'); return r; } print(sloppy()); Object.defineProperty(String.prototype, 'tag', {configurable: true, get: function () { 'use strict'; return typeof this; }}); print(sloppy()); delete String.prototype.tag; print(sloppy()); Object.defineProperty(String.prototype, 'tag', {configurable: true, get: function () { return typeof this; }}); print(sloppy()); delete String.prototype.tag; Object.prototype.tag = 'far'; print(sloppy()); String.prototype.tag = 'near'; print(sloppy()); delete String.prototype.tag; print(sloppy());
        "#,
    );
}

#[test]
fn a_new_prototype_for_string_prototype_is_seen_with_a_live_entry() {
    assert_same(
        r#"
        function has(s) { var r; for (var i = 0; i < 40; i++) r = s.hasOwnProperty('0'); return r; } print(has('ab')); Object.setPrototypeOf(String.prototype, { hasOwnProperty: function () { return 'other prototype'; } }); print(has('ab')); Object.setPrototypeOf(String.prototype, Object.prototype); print(has('ab'));
        "#,
    );
}

#[test]
fn a_second_realm_reads_its_own_string_prototype() {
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
    // One function of this realm, and one of the other called from it: each reads its own realm's `String.prototype`.
    let source = "String.prototype.realmName = 'ours'; frame.String.prototype.realmName = 'theirs';\
        var theirs = frame.Function('var r; for (var i = 0; i < 3; i++) r = \"x\".realmName; return r;');\
        function read(s) { return s.realmName; }\
        var out = [];\
        for (var w = 0; w < 40; w++) { var seen = read('a') + ' ' + theirs() + ' ' + read('a'); if (w === 0 || w === 39) out.push(seen); }\
        print(out.join('|'));";
    let script = vm.load(&compile(source, 1 << 20).expect("compile")).expect("load");
    vm.run(script).expect("run");
    assert_eq!(vm.output(), ["ours theirs ours|ours theirs ours"]);
}
