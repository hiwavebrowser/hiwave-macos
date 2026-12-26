//! Tests for `Class::Proxy` and all 13 internal-method hooks in `sg-vm`.
//! Uses a test-only `makeProxy` / `revokeProxy` / `op_*` harness; global `Proxy` stays unbuilt until Step 4.
use sg_bytecode::compile;
use sg_vm::model::Model;
use sg_vm::{intrinsic, Args, Attrs, Class, Halt, Key, Local, NativeFn, Property, Scope, Store, Vm};

fn install_harness<S: Store>(vm: &Vm<S>) {
    let cx = vm.scope();
    let global = cx.at(intrinsic::GLOBAL);

    fn make_proxy<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Result<Local<'s>, Halt> {
        cx.new_proxy(args.get(0), args.get(1))
    }
    fn revoke<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Result<Local<'s>, Halt> {
        let p = args.get(0);
        if cx.is_object(p) && cx.class(p) == Class::Proxy {
            cx.revoke_proxy(p);
        }
        Ok(cx.undefined())
    }
    fn get_proto<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Result<Local<'s>, Halt> {
        cx.proto(args.get(0))
    }
    fn set_proto<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Result<Local<'s>, Halt> {
        Ok(cx.boolean(cx.set_proto(args.get(0), args.get(1))?))
    }
    fn is_ext<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Result<Local<'s>, Halt> {
        Ok(cx.boolean(cx.is_extensible(args.get(0))?))
    }
    fn prevent_ext<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Result<Local<'s>, Halt> {
        Ok(cx.boolean(cx.prevent_extensions(args.get(0))?))
    }
    fn is_arr<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Result<Local<'s>, Halt> {
        Ok(cx.boolean(cx.is_array(args.get(0))?))
    }
    fn keys<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Result<Local<'s>, Halt> {
        let arr = cx.array()?;
        for (i, k) in cx.own_keys(args.get(0))?.into_iter().enumerate() {
            cx.define(arr, Key::Index(i as u32), cx.key_value(k)?, Attrs::DATA)?;
        }
        Ok(arr)
    }
    fn def_prop<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Result<Local<'s>, Halt> {
        let obj = args.get(0);
        let key = cx.to_key(args.get(1))?;
        let d = args.get(2);
        let has = |n: &str| -> Result<bool, Halt> { cx.has(d, cx.key(n)?) };
        let value = if has("value")? { Some(cx.get(d, cx.key("value")?)?) } else { None };
        let writable = if has("writable")? { Some(cx.to_boolean(cx.get(d, cx.key("writable")?)?)) } else { None };
        let enumerable = if has("enumerable")? { Some(cx.to_boolean(cx.get(d, cx.key("enumerable")?)?)) } else { None };
        let configurable = if has("configurable")? { Some(cx.to_boolean(cx.get(d, cx.key("configurable")?)?)) } else { None };
        let prop = Property { value, getter: None, setter: None, writable, enumerable, configurable };
        Ok(cx.boolean(cx.define_own(obj, key, &prop)?))
    }
    fn get_desc<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Result<Local<'s>, Halt> {
        let obj = args.get(0);
        let key = cx.to_key(args.get(1))?;
        let Some((attrs, value, _)) = cx.own(obj, key)? else { return Ok(cx.undefined()) };
        let out = cx.object()?;
        cx.define(out, cx.key("value")?, value, Attrs::DATA)?;
        cx.define(out, cx.key("writable")?, cx.boolean(attrs.writable()), Attrs::DATA)?;
        cx.define(out, cx.key("enumerable")?, cx.boolean(attrs.enumerable()), Attrs::DATA)?;
        cx.define(out, cx.key("configurable")?, cx.boolean(attrs.configurable()), Attrs::DATA)?;
        Ok(out)
    }

    let entries: [(&str, u32, NativeFn<S>); 10] = [
        ("makeProxy", 2, make_proxy::<S>),
        ("revokeProxy", 1, revoke::<S>),
        ("getProto", 1, get_proto::<S>),
        ("setProto", 2, set_proto::<S>),
        ("isExt", 1, is_ext::<S>),
        ("preventExt", 1, prevent_ext::<S>),
        ("isArr", 1, is_arr::<S>),
        ("ownKeys", 1, keys::<S>),
        ("defProp", 3, def_prop::<S>),
        ("getDesc", 2, get_desc::<S>),
    ];
    for (name, len, f) in entries {
        let func = cx.function(name, len, f).unwrap();
        cx.define(global, cx.key(name).unwrap(), func, Attrs::HIDDEN).unwrap();
    }
}

fn run(source: &str) -> Vec<String> {
    let source = source.to_owned();
    std::thread::Builder::new()
        .stack_size(32 << 20)
        .spawn(move || {
            for stress in [0, 1] {
                let vm = Vm::new(Model::new(1 << 20, stress)).unwrap();
                install_harness(&vm);
                let f = compile(&source, 16 << 20).expect("compile");
                let id = vm.load(&f).expect("load");
                vm.run(id).unwrap_or_else(|e| panic!("stress {stress} failed: {e:?} (output: {:?})", vm.output()));
                if stress == 1 {
                    return vm.output();
                }
            }
            unreachable!()
        })
        .expect("thread")
        .join()
        .expect("run")
}

#[test]
fn proxy_get_set_has_delete_traps_and_forwarding() {
    let out = run(r"
        var log = '';
        function add(s) { log += (log ? ',' : '') + s; }
        var target = { a: 1, b: 2 };
        var p = makeProxy(target, {
            get(t, k, r) { add('get:' + k + ':' + (r === p)); return k in t ? t[k] * 10 : 99; },
            set(t, k, v, r) { add('set:' + k + '=' + v + ':' + (r === p)); t[k] = v; return true; },
            has(t, k) { add('has:' + k); return k === 'ghost' || (k in t); },
            deleteProperty(t, k) { add('del:' + k); return delete t[k]; },
        });
        print(p.a, p.missing, 'ghost' in p, 'nope' in p);
        p.c = 3;
        print(target.c, delete p.b, 'b' in target);
        print(log);
        // Forwarding without traps:
        var fwd = makeProxy(target, {});
        fwd.d = 4;
        print(fwd.a, fwd.d, 'd' in fwd, delete fwd.d, 'd' in target);
    ");
    assert_eq!(out, vec![
        "10 99 true false",
        "3 true false",
        "get:a:true,get:missing:true,has:ghost,has:nope,set:c=3:true,del:b",
        "1 4 true true false",
    ]);
}

#[test]
fn proxy_call_construct_and_revocation() {
    let out = run(r"
        function add(x, y) { return x + y; }
        var fp = makeProxy(add, {
            apply(t, th, args) { return t(args[0], args[1]) * 2; },
            construct(t, args, nt) { return { sum: args[0] + args[1], same: nt === fp }; },
        });
        print(typeof fp, fp(3, 4), new fp(5, 6).sum, new fp(5, 6).same);
        // Arrow function is callable, not constructible:
        var ap = makeProxy((x) => x + 1, {});
        print(typeof ap, ap(10));
        try { new ap(); print('bad'); } catch (e) { print(e.name); }
        // Revocation preserves typeof but throws TypeError on every operation:
        revokeProxy(fp);
        print(typeof fp);
        var fns = [() => fp.x, () => (fp.x = 1), () => ('x' in fp), () => delete fp.x, () => fp(), () => new fp(), () => isArr(fp)];
        for (var i = 0; i < fns.length; i++) {
            try { fns[i](); print('bad'); } catch (e) { print(e.name); }
        }
    ");
    assert_eq!(out, vec![
        "function 14 11 true",
        "function 11",
        "TypeError",
        "function",
        "TypeError",
        "TypeError",
        "TypeError",
        "TypeError",
        "TypeError",
        "TypeError",
        "TypeError",
    ]);
}

#[test]
fn proxy_proto_extensible_keys_descriptors_for_in_instanceof_is_array() {
    let out = run(r"
        var arr = [1, 2];
        var pa = makeProxy(arr, {});
        var ppa = makeProxy(pa, {});
        print(isArr(pa), isArr(ppa), isArr(makeProxy({}, {})));

        // for-in respects proxy ownKeys and skips non-enumerable:
        var t = { a: 1, b: 2 };
        defProp(t, 'h', { value: 3, enumerable: false, configurable: true, writable: true });
        var pf = makeProxy(t, { ownKeys() { return ['b', 'h', 'a']; } });
        var seen = '';
        for (var k in pf) seen += (seen ? ',' : '') + k;
        print(seen);

        // instanceof walks getPrototypeOf trap:
        function C() {}
        var pi = makeProxy({}, { getPrototypeOf() { return C.prototype; } });
        print(pi instanceof C, getProto(pi) === C.prototype);

        // setPrototypeOf / isExtensible / preventExtensions / defineProperty / getOwnPropertyDescriptor:
        var target = { x: 1 };
        var p = makeProxy(target, {
            setPrototypeOf(t, proto) { return setProto(t, proto); },
            isExtensible(t) { return isExt(t); },
            preventExtensions(t) { return preventExt(t); },
            defineProperty(t, k, d) { return defProp(t, k, d); },
            getOwnPropertyDescriptor(t, k) { return getDesc(t, k); },
        });
        var proto = { inherited: 7 };
        print(setProto(p, proto), p.inherited, defProp(p, 'y', { value: 2, writable: true, enumerable: true, configurable: true }), getDesc(p, 'y').value);
        print(isExt(p), preventExt(p), isExt(p));
    ");
    assert_eq!(out, vec![
        "true true false",
        "b,a",
        "true true",
        "true 7 true 2",
        "true true false",
    ]);
}

#[test]
fn proxy_invariants_and_cycles() {
    let out = run(r"
        var t = {};
        defProp(t, 'fixed', { value: 10, writable: false, enumerable: true, configurable: false });
        var badGet = makeProxy(t, { get() { return 99; } });
        try { badGet.fixed; print('bad'); } catch (e) { print('get:' + e.name); }
        var badHas = makeProxy(t, { has() { return false; } });
        try { 'fixed' in badHas; print('bad'); } catch (e) { print('has:' + e.name); }
        var badDel = makeProxy(t, { deleteProperty() { return true; } });
        try { delete badDel.fixed; print('bad'); } catch (e) { print('del:' + e.name); }
        var badKeys = makeProxy(t, { ownKeys() { return []; } });
        try { ownKeys(badKeys); print('bad'); } catch (e) { print('keys:' + e.name); }
        var badExt = makeProxy(t, { isExtensible() { return false; } });
        try { isExt(badExt); print('bad'); } catch (e) { print('ext:' + e.name); }
        var badPrev = makeProxy(t, { preventExtensions() { return true; } });
        try { preventExt(badPrev); print('bad'); } catch (e) { print('prev:' + e.name); }
        var badCtor = makeProxy(function () {}, { construct() { return 42; } });
        try { new badCtor(); print('bad'); } catch (e) { print('ctor:' + e.name); }

        // Self-prototype proxy throws RangeError instead of hanging:
        var selfProto = makeProxy({}, { getPrototypeOf() { return selfProto; } });
        function F() {}
        try { selfProto instanceof F; print('bad'); } catch (e) { print('cycle-inst:' + e.name); }
        try { for (var k in selfProto) {} print('bad'); } catch (e) { print('cycle-forin:' + e.name); }
    ");
    assert_eq!(out, vec![
        "get:TypeError",
        "has:TypeError",
        "del:TypeError",
        "keys:TypeError",
        "ext:TypeError",
        "prev:TypeError",
        "ctor:TypeError",
        "cycle-inst:RangeError",
        "cycle-forin:RangeError",
    ]);
}
