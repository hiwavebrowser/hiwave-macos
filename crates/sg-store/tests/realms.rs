//! Multiple realms in one `HeapStore` with full `sg-builtins`: separate intrinsics, `instanceof` across realms,
//! cross-realm `Error` prototypes, shared `Symbol.for` registry, shared compiled programs, and repeated realm drop.

use sg_bytecode::compile;
use sg_store::HeapStore;
use sg_vm::{intrinsic, Attrs, RealmId, Store, Vm};
use std::rc::Rc;

fn compile_ok(source: &str) -> Rc<sg_bytecode::Function> {
    compile(source, 1 << 20).expect("compile")
}

#[test]
fn heap_store_multiple_realms_with_full_builtins_under_stress() {
    let vm = Vm::new(HeapStore::new(8192, 1)).unwrap();
    sg_builtins::install(&vm).unwrap();

    let iframe = vm.new_realm().unwrap();
    vm.with_realm(iframe, || sg_builtins::install(&vm)).unwrap();
    assert_eq!(vm.active_realm(), RealmId::MAIN);

    // One compiled script runs in both realms.
    let setup = vm
        .load(&compile_ok(
            "var who = 'unset';\
             function makeArray() { return [10, 20]; }\
             function makeObj() { return { a: 1 }; }\
             function makeRegex() { return /ab+c/i; }\
             function failType() { null.prop; }\
             function sym() { return Symbol.for('agent-shared'); }\
             function makeCounter() { let n = 0; return function () { n += 1; return n; }; }",
        ))
        .unwrap();
    vm.run(setup).unwrap();
    vm.run_in_realm(iframe, setup).unwrap();

    {
        let cx = vm.scope();
        let main_global = cx.at(intrinsic::GLOBAL);
        let child_global = cx.realm_global(iframe).unwrap();
        cx.define(main_global, cx.key("iframe").unwrap(), child_global, Attrs::DATA).unwrap();
    }

    let check = vm
        .load(&compile_ok(
            "who = 'main';\
             iframe.who = 'iframe';\
             var a1 = makeArray();\
             var a2 = iframe.makeArray();\
             var o2 = iframe.makeObj();\
             var r2 = iframe.makeRegex();\
             var errIsChildTypeError = false;\
             var errIsMainTypeError = false;\
             try { iframe.failType(); } catch (e) {\
               errIsChildTypeError = e instanceof iframe.TypeError;\
               errIsMainTypeError = e instanceof TypeError;\
             }\
             var c2 = iframe.makeCounter();\
             var c2vals = c2() + ':' + c2();\
             globalThis.__summary = [\
               who,\
               iframe.who,\
               a1 instanceof Array,\
               a2 instanceof Array,\
               a2 instanceof iframe.Array,\
               Array.isArray(a2),\
               o2 instanceof Object,\
               o2 instanceof iframe.Object,\
               r2 instanceof iframe.RegExp,\
               r2.test('ABBC'),\
               errIsChildTypeError,\
               errIsMainTypeError,\
               sym() === iframe.sym(),\
               Symbol.keyFor(iframe.sym()),\
               Object.keys(iframe).indexOf('who') >= 0,\
               c2vals\
             ].join(',');",
        ))
        .unwrap();
    vm.run(check).unwrap();
    assert_eq!(vm.active_realm(), RealmId::MAIN);

    {
        let cx = vm.scope();
        let summary = cx.get_named(cx.at(intrinsic::GLOBAL), "__summary").unwrap();
        assert_eq!(
            String::from_utf16_lossy(&cx.units(summary)),
            "main,iframe,true,false,true,true,false,true,true,true,true,false,true,agent-shared,true,1:2"
        );
    }

    // Create and drop 6 more realms with full builtins (verifies `Attached` sharing & realm GC cleanup).
    for i in 0..6 {
        let r = vm.new_realm().unwrap();
        vm.with_realm(r, || sg_builtins::install(&vm)).unwrap();
        vm.run_in_realm(r, setup).unwrap();
        let set_i = vm.load(&compile_ok(&format!("who = 'r{i}';"))).unwrap();
        vm.run_in_realm(r, set_i).unwrap();
        vm.drop_realm(r);
    }

    vm.drop_realm(iframe);
}

#[test]
fn held_global_keeps_properties_after_drop_realm() {
    let vm = Vm::new(HeapStore::new(8192, 1)).unwrap();
    sg_builtins::install(&vm).unwrap();

    let child = vm.new_realm().unwrap();
    vm.with_realm(child, || sg_builtins::install(&vm)).unwrap();

    let setup = vm
        .load(&compile_ok(
            "(function (g) {\
               var d = { title: 'child-title' };\
               g.doc = d;\
               Object.defineProperty(g, 'acc', { get: function () { return d.title; }, enumerable: true, configurable: true });\
             })(globalThis);",
        ))
        .unwrap();
    vm.run_in_realm(child, setup).unwrap();

    {
        let cx = vm.scope();
        let main_global = cx.at(intrinsic::GLOBAL);
        let child_global = cx.realm_global(child).unwrap();
        cx.define(main_global, cx.key("held").unwrap(), child_global, Attrs::DATA).unwrap();
    }

    vm.drop_realm(child);
    vm.collect();

    let check = vm
        .load(&compile_ok(
            "held.extra = 42;\
             globalThis.__res = [held.doc.title, held.acc, held.extra, Object.keys(held).indexOf('doc') >= 0].join(',');",
        ))
        .unwrap();
    vm.run(check).unwrap();

    let cx = vm.scope();
    let res = cx.get_named(cx.at(intrinsic::GLOBAL), "__res").unwrap();
    assert_eq!(String::from_utf16_lossy(&cx.units(res)), "child-title,child-title,42,true");
}

/// A realm's number is never used again, and a function has 16 bits for its own.
#[test]
fn realms_run_out() {
    let store = HeapStore::new(8192, 0);
    for id in 1..=u32::from(u16::MAX) {
        assert_eq!(store.new_realm(), Some(id));
        store.drop_realm(id);
    }
    assert_eq!(store.new_realm(), None);
}

/// A method of one realm given an expression of another works as the language says: what the other realm changed
/// counts, what this one changed does not, and what it makes is of the method's own realm. Chrome 148 answers the
/// same with a frame's `RegExp`.
#[test]
fn a_regexp_of_another_realm_answers_to_its_own_prototype() {
    for stress in [0, 1] {
        let vm = Vm::new(HeapStore::new(8192, stress)).unwrap();
        sg_builtins::install(&vm).unwrap();
        let other = vm.new_realm().unwrap();
        vm.with_realm(other, || sg_builtins::install(&vm)).unwrap();
        vm.run_in_realm(other, vm.load(&compile_ok("function make(p, f) { return new RegExp(p, f); }")).unwrap()).unwrap();
        {
            let cx = vm.scope();
            let (main, child) = (cx.at(intrinsic::GLOBAL), cx.realm_global(other).unwrap());
            cx.define(main, cx.key("other").unwrap(), child, Attrs::DATA).unwrap();
        }
        let source = r"var log = [];
            function all(r) {
                return [r[Symbol.replace]('abcb', '[$1]'), 'abcb'.replace(r, function (m, b, at) { return at; }), 'abcb'.split(r), 'abcb'.match(r), 'abcb'.search(r)].join('|');
            }
            function use(name) { log.push(name + ' ' + all(/(b)/g) + ' ' + all(other.make('(b)', 'g'))); }
            use('as made');
            var made = 'abcb'.split(other.make('b')), theirs = other.make('b')[Symbol.split]('abcb');
            log.push(made instanceof Array, theirs instanceof other.Array, theirs instanceof Array);
            RegExp.prototype[Symbol.replace].call(other.make('(c)'), 'abcb', '');
            log.push(RegExp.$1 + '/' + other.RegExp.$1);
            var ours = RegExp.prototype.exec, exec = other.RegExp.prototype.exec;
            other.RegExp.prototype.exec = function (s) { return null; };
            use('their exec');
            other.RegExp.prototype.exec = exec;
            RegExp.prototype.exec = function (s) { return null; };
            use('our exec');
            RegExp.prototype.exec = ours;
            Object.defineProperty(other.RegExp.prototype, 'flags', {get: function () { return ''; }, configurable: true});
            use('their flags');
            print(log.join('\n'));";
        vm.run(vm.load(&compile_ok(source)).unwrap()).unwrap();
        let (found, none) = ("a[b]c[b]|a1c3|a,b,c,b,|b,b|1", "abcb|abcb|abcb||-1");
        // Without a `g` in the flags `replace` and `match` go on from `lastIndex`; `split` makes its own expression.
        let first = "a[b]cb|abc3|a,b,c,b,||1";
        let want = format!(
            "as made {found} {found}\nfalse\ntrue\nfalse\nb/c\ntheir exec {found} {none}\nour exec {none} {found}\ntheir flags {found} {first}"
        );
        assert_eq!(vm.output().join("\n"), want, "stress {stress}");
    }
}

/// Native code runs in the realm of its function, however it is called, and the caller's realm is back after it,
/// also when it throws. Run by `cargo test -p sg-store --test realms`.
#[test]
fn native_code_of_another_realm_runs_in_its_own_realm() {
    let vm = Vm::new(HeapStore::new(8192, 1)).unwrap();
    sg_builtins::install(&vm).unwrap();
    let iframe = vm.new_realm().unwrap();
    vm.with_realm(iframe, || sg_builtins::install(&vm)).unwrap();
    {
        let cx = vm.scope();
        let global = cx.at(intrinsic::GLOBAL);
        let other = cx.realm_global(iframe).unwrap();
        cx.define(global, cx.key("frame").unwrap(), other, Attrs::DATA).unwrap();
    }
    let source = "var out = [];\
        function theirs(a) { return Object.getPrototypeOf(a) === frame.Array.prototype && Object.getPrototypeOf(a) !== Array.prototype; }\
        function ours(a) { return Object.getPrototypeOf(a) === Array.prototype; }\
        var F = frame.Array, call = Function.prototype.call, bound = F.bind(null, 2);\
        for (var i = 0; i < 3; i++) {\
            out.push(theirs(F(2)), theirs(new F(2)), theirs(F.call(null, 2)), theirs(F.apply(null, [2])), theirs(bound()),\
                theirs(new bound()), theirs(Reflect.apply(F, null, [2])), theirs(Reflect.construct(F, [2])), theirs(call.call(F, null, 2)),\
                theirs(frame.Array.of(1)), theirs(frame.Object.keys({a: 1})), theirs([3].map.call([1], F)[0]), ours(Array(2)), ours([1].concat(F(1))));\
            try { F(-1); out.push('no throw'); } catch (e) { out.push(e instanceof frame.RangeError, e instanceof RangeError, ours(Array(1))); }\
            try { frame.Object.defineProperty(1, 'x', {}); } catch (e) { out.push(e instanceof frame.TypeError, e instanceof TypeError, ours([])); }\
        }\
        globalThis.__res = out.join();";
    let script = vm.load(&compile_ok(source)).unwrap();
    vm.run(script).unwrap();
    assert_eq!(vm.active_realm(), RealmId::MAIN);
    let cx = vm.scope();
    let res = cx.get_named(cx.at(intrinsic::GLOBAL), "__res").unwrap();
    let round = "true,true,true,true,true,true,true,true,true,true,true,true,true,true,true,false,true,true,false,true";
    assert_eq!(String::from_utf16_lossy(&cx.units(res)), [round; 3].join(","));
}
