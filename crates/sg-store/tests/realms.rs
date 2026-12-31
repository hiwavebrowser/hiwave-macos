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
