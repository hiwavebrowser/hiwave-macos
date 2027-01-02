//! Multiple realms in one `Vm` and `Model` moving GC: isolated globals and prototypes, cross-realm calls and
//! exception unwinding, shared compiled programs, and `drop_realm` cleanup.

use sg_bytecode::compile;
use sg_vm::model::Model;
use sg_vm::{intrinsic, Attrs, RealmId, Vm};
use std::rc::Rc;

fn compile_ok(source: &str) -> Rc<sg_bytecode::Function> {
    compile(source, 1 << 20).expect("compile")
}

#[test]
fn multiple_realms_isolate_globals_and_switch_on_cross_realm_calls_and_throws() {
    let vm = Vm::new(Model::new(4096, 1)).unwrap();
    assert_eq!(vm.active_realm(), RealmId::MAIN);

    let child = vm.new_realm().unwrap();
    assert_ne!(child, RealmId::MAIN);
    assert_eq!(vm.active_realm(), RealmId::MAIN);

    // Load ONE compiled script and run it in both realms.
    let shared_script = vm
        .load(&compile_ok(
            "var tag = 'init';\
             function getTag() { return tag; }\
             function makeArr() { return [1, 2, 3]; }\
             function boom() { null.x; }",
        ))
        .unwrap();
    vm.run(shared_script).unwrap();
    vm.run_in_realm(child, shared_script).unwrap();
    assert_eq!(vm.active_realm(), RealmId::MAIN);

    // Expose child's globalThis on main's globalThis as `frame`.
    {
        let cx = vm.scope();
        let main_global = cx.at(intrinsic::GLOBAL);
        let child_global = cx.realm_global(child).unwrap();
        cx.define(main_global, cx.key("frame").unwrap(), child_global, Attrs::DATA).unwrap();
    }

    // Mutate globals independently and verify cross-realm property access, function calls, and prototypes.
    let test_pure = vm
        .load(&compile_ok(
            "tag = 'main';\
             frame.tag = 'child';\
             var mainArr = makeArr();\
             var childArr = frame.makeArr();\
             var caught = '';\
             try { frame.boom(); } catch (e) { caught = e.name; }\
             globalThis.__res = getTag() + '|' + frame.getTag() + '|' + tag + '|' + frame.tag + '|' + mainArr.length + '|' + childArr.length + '|' + caught;",
        ))
        .unwrap();
    vm.run(test_pure).unwrap();
    assert_eq!(vm.active_realm(), RealmId::MAIN);

    {
        let cx = vm.scope();
        let res = cx.get_named(cx.at(intrinsic::GLOBAL), "__res").unwrap();
        assert_eq!(String::from_utf16_lossy(&cx.units(res)), "main|child|main|child|3|3|TypeError");
        // Verify child's array prototype differs from main's array prototype.
        let main_arr = cx.get_named(cx.at(intrinsic::GLOBAL), "mainArr").unwrap();
        let child_arr = cx.get_named(cx.at(intrinsic::GLOBAL), "childArr").unwrap();
        let main_proto = cx.proto(main_arr).unwrap();
        let child_proto = cx.proto(child_arr).unwrap();
        assert!(!cx.same(main_proto, child_proto));
    }

    // Drop child realm and verify main continues cleanly under GC.
    {
        let cx = vm.scope();
        let g = cx.at(intrinsic::GLOBAL);
        cx.set(g, cx.key("frame").unwrap(), cx.undefined()).unwrap();
        cx.set(g, cx.key("childArr").unwrap(), cx.undefined()).unwrap();
    }
    vm.drop_realm(child);
    let churn = vm.load(&compile_ok("var s = ''; for (var i = 0; i < 20; i++) s = tag + i; globalThis.__after = s;")).unwrap();
    vm.run(churn).unwrap();
    {
        let cx = vm.scope();
        let after = cx.get_named(cx.at(intrinsic::GLOBAL), "__after").unwrap();
        assert_eq!(String::from_utf16_lossy(&cx.units(after)), "main19");
    }
}
