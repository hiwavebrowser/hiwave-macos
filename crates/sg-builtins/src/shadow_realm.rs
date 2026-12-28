//! `ShadowRealm` (TC39 Stage 3 ShadowRealm API).
use crate::{built, global, link, members, Out};
use sg_vm::{kept, names, Args, Attrs, Class, ErrorKind, Halt, Key, Local, RealmId, Scope, Store};

const SLOT_REALM: u8 = 0;

/// WrappedFunction closure slots: target callable, target realm id, caller realm id.
const WF_TARGET: u8 = 0;
const WF_TARGET_REALM: u8 = 1;
const WF_CALLER_REALM: u8 = 2;

pub(crate) fn install<S: Store>(outer: &Scope<'_, S>) -> Result<(), Halt> {
    let cx = outer.child();
    let proto = cx.object()?;
    cx.keep(kept::SHADOW_REALM, proto);
    let ctor = cx.constructor("ShadowRealm", 0, construct::<S>)?;
    cx.define(ctor, names::PROTOTYPE, proto, Attrs::NONE)?;
    link(&cx, proto, ctor)?;
    members(
        &cx,
        proto,
        &[
            built("evaluate", 1, evaluate::<S>),
            built("importValue", 2, import_value::<S>),
        ],
    )?;
    cx.define(proto, Key::TO_STRING_TAG, cx.string("ShadowRealm")?, Attrs::CONFIGURABLE)?;
    global(&cx, "ShadowRealm", ctor)
}

fn construct<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    if args.new_target().is_none() {
        return Err(cx.type_error("Constructor ShadowRealm requires 'new'"));
    }
    let default = cx.at(kept::SHADOW_REALM);
    let proto = match args.new_target() {
        Some(target) if !cx.same(target, args.callee()) => {
            let own = cx.get(target, names::PROTOTYPE)?;
            if cx.is_object(own) { own } else { default }
        }
        _ => default,
    };
    let vm = cx.vm();
    let target_realm = vm.new_realm()?;
    vm.with_realm(target_realm, || crate::install(vm))?;
    let obj = cx.object_with(proto, Class::ShadowRealm, 1)?;
    cx.set_slot(obj, SLOT_REALM, cx.int(target_realm.raw() as i32));
    Ok(obj)
}

fn check_realm<S: Store>(cx: &Scope<'_, S>, this: Local) -> Result<RealmId, Halt> {
    if !cx.is_object(this) || cx.class(this) != Class::ShadowRealm {
        return Err(cx.type_error("Receiver must be a ShadowRealm"));
    }
    let raw = cx.to_number(cx.slot(this, SLOT_REALM)?)? as u32;
    Ok(RealmId::from_raw(raw))
}

/// Transfers a value across a ShadowRealm callable boundary (`GetWrappedValue`).
/// Primitives pass directly; callables become WrappedFunctions in `dest_realm`; other objects throw `TypeError`.
fn wrap_value<'s, S: Store>(
    cx: &'s Scope<'_, S>,
    dest_realm: RealmId,
    src_realm: RealmId,
    value: Local<'s>,
) -> Out<'s> {
    if !cx.is_object(value) {
        return Ok(value);
    }
    if !cx.is_callable(value) {
        return Err(cx.type_error("ShadowRealm boundary only permits primitives and callable functions"));
    }
    let vm = cx.vm();
    let pinned_target = cx.pin(value);
    let meta = vm.with_realm(src_realm, || {
        let scx = vm.scope();
        let target = scx.pinned(pinned_target)?;
        let len_val = scx.get(target, names::LENGTH)?;
        let len = if matches!(scx.kind(len_val), sg_vm::Kind::Int32 | sg_vm::Kind::Double) {
            let n = scx.to_number(len_val)?;
            if n.is_nan() || n <= 0.0 {
                0
            } else if n.is_infinite() || n > u32::MAX as f64 {
                u32::MAX
            } else {
                n.trunc() as u32
            }
        } else {
            0
        };
        let name_val = scx.get(target, names::NAME)?;
        let name = if scx.is_string(name_val) {
            String::from_utf16_lossy(&scx.units(name_val))
        } else {
            String::new()
        };
        Ok((len, name))
    });
    let (len, name) = match meta {
        Ok(m) => m,
        Err(Halt::Throw) => {
            let _ = cx.caught();
            vm.unpin(pinned_target);
            return Err(cx.type_error("Failed to inspect callable across ShadowRealm boundary"));
        }
        Err(halt) => {
            vm.unpin(pinned_target);
            return Err(halt);
        }
    };
    let pinned_wf = vm.with_realm(dest_realm, || {
        let dcx = vm.scope();
        let target = dcx.pinned(pinned_target)?;
        let wrapped = dcx.closure(&name, len.min(u16::MAX as u32) as u16, wrapped_call::<S>, false, 3)?;
        if len > u16::MAX as u32 {
            dcx.define(wrapped, names::LENGTH, dcx.number(f64::from(len)), Attrs::CONFIGURABLE)?;
        }
        dcx.set_slot(wrapped, WF_TARGET, target);
        dcx.set_slot(wrapped, WF_TARGET_REALM, dcx.int(src_realm.raw() as i32));
        dcx.set_slot(wrapped, WF_CALLER_REALM, dcx.int(dest_realm.raw() as i32));
        Ok(dcx.pin(wrapped))
    });
    vm.unpin(pinned_target);
    let wf_handle = pinned_wf?;
    let local = cx.pinned(wf_handle)?;
    vm.unpin(wf_handle);
    Ok(local)
}

fn wrapped_call<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let callee = args.callee();
    let target = cx.slot(callee, WF_TARGET)?;
    let target_realm = RealmId::from_raw(cx.to_number(cx.slot(callee, WF_TARGET_REALM)?)? as u32);
    let caller_realm = RealmId::from_raw(cx.to_number(cx.slot(callee, WF_CALLER_REALM)?)? as u32);

    let vm = cx.vm();
    let mut wrapped_args = Vec::with_capacity(args.len());
    for i in 0..args.len() {
        let arg = args.get(i);
        let w = wrap_value(cx, target_realm, caller_realm, arg)?;
        wrapped_args.push(cx.pin(w));
    }
    let pinned_target = cx.pin(target);
    let res = vm.with_realm(target_realm, || {
        let tcx = vm.scope();
        let tf = tcx.pinned(pinned_target)?;
        let mut locals = Vec::with_capacity(wrapped_args.len());
        for &h in &wrapped_args {
            locals.push(tcx.pinned(h)?);
        }
        let ret = tcx.call(tf, tcx.undefined(), &locals)?;
        Ok(tcx.pin(ret))
    });
    vm.unpin(pinned_target);
    for h in wrapped_args {
        vm.unpin(h);
    }
    match res {
        Ok(ret_handle) => {
            let ret_val = cx.pinned(ret_handle)?;
            vm.unpin(ret_handle);
            wrap_value(cx, caller_realm, target_realm, ret_val)
        }
        Err(Halt::Throw) => {
            let _ = cx.caught();
            Err(cx.type_error("Wrapped function call threw across ShadowRealm boundary"))
        }
        Err(halt) => Err(halt),
    }
}

fn evaluate<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let target_realm = check_realm(cx, args.this())?;
    let source_val = args.get(0);
    if !cx.is_string(source_val) {
        return Err(cx.type_error("ShadowRealm.prototype.evaluate requires a string"));
    }
    let source = String::from_utf16_lossy(&cx.units(source_val));
    let vm = cx.vm();
    let caller_realm = vm.active_realm();
    let compiled = vm.with_realm(target_realm, || {
        let tcx = vm.scope();
        tcx.compile_script(&source)
    });
    let prog = match compiled {
        Ok(id) => id,
        Err(Halt::Throw) => {
            let err = cx.caught()?;
            let name = cx.get(err, names::NAME).ok().and_then(|v| {
                cx.is_string(v).then(|| String::from_utf16_lossy(&cx.units(v)))
            });
            let msg = cx.get(err, names::MESSAGE).ok().and_then(|v| {
                cx.is_string(v).then(|| String::from_utf16_lossy(&cx.units(v)))
            }).unwrap_or_else(|| "Syntax error in ShadowRealm.prototype.evaluate".to_owned());
            if name.as_deref() == Some("SyntaxError") {
                return Err(cx.error(ErrorKind::Syntax, &msg));
            }
            return Err(cx.type_error(&msg));
        }
        Err(halt) => return Err(halt),
    };
    let exec = vm.with_realm(target_realm, || {
        let tcx = vm.scope();
        let val = tcx.run(prog)?;
        Ok(tcx.pin(val))
    });
    match exec {
        Ok(handle) => {
            let val = cx.pinned(handle)?;
            vm.unpin(handle);
            wrap_value(cx, caller_realm, target_realm, val)
        }
        Err(Halt::Throw) => {
            let _ = cx.caught();
            Err(cx.type_error("Evaluation threw across ShadowRealm boundary"))
        }
        Err(halt) => Err(halt),
    }
}

fn import_value<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let target_realm = check_realm(cx, args.this())?;
    let spec = String::from_utf16_lossy(&cx.to_units(args.get(0))?);
    let export_val = args.get(1);
    if !cx.is_string(export_val) {
        return Err(cx.type_error("ShadowRealm.prototype.importValue exportName must be a string"));
    }
    let export_name = String::from_utf16_lossy(&cx.units(export_val));
    let caller_realm = cx.vm().active_realm();
    let promise = crate::new_promise(cx)?;
    let pinned_promise = cx.pin(promise);
    let vm = cx.vm();
    let escaped_spec = serde_escape_js(&spec);
    let script = format!("import({escaped_spec})");
    let import_res = vm.with_realm(target_realm, || {
        let tcx = vm.scope();
        let id = tcx.compile_script(&script)?;
        let p = tcx.run(id)?;
        let on_ok = tcx.closure("", 1, import_value_resolve::<S>, false, 4)?;
        tcx.set_slot(on_ok, 0, tcx.pinned(pinned_promise)?);
        tcx.set_slot(on_ok, 1, tcx.string(&export_name)?);
        tcx.set_slot(on_ok, 2, tcx.int(caller_realm.raw() as i32));
        tcx.set_slot(on_ok, 3, tcx.int(target_realm.raw() as i32));
        let on_err = tcx.closure("", 1, import_value_reject::<S>, false, 2)?;
        tcx.set_slot(on_err, 0, tcx.pinned(pinned_promise)?);
        tcx.set_slot(on_err, 1, tcx.int(caller_realm.raw() as i32));
        let then_fn = tcx.get(p, names::THEN)?;
        tcx.call(then_fn, p, &[on_ok, on_err])?;
        Ok(())
    });
    vm.unpin(pinned_promise);
    if let Err(Halt::Throw) = import_res {
        let _ = cx.caught();
        let _ = cx.type_error("ShadowRealm.prototype.importValue failed");
        let reason = cx.caught()?;
        crate::reject_promise(cx, promise, reason)?;
    } else if let Err(halt) = import_res {
        return Err(halt);
    }
    Ok(promise)
}

fn import_value_resolve<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let callee = args.callee();
    let promise = cx.slot(callee, 0)?;
    let export_key = cx.to_key(cx.slot(callee, 1)?)?;
    let caller_realm = RealmId::from_raw(cx.to_number(cx.slot(callee, 2)?)? as u32);
    let target_realm = RealmId::from_raw(cx.to_number(cx.slot(callee, 3)?)? as u32);
    let ns = args.get(0);
    let has = cx.has_own(ns, export_key)?;
    let vm = cx.vm();
    let pinned_p = cx.pin(promise);
    if !has {
        let _ = vm.with_realm(caller_realm, || {
            let ccx = vm.scope();
            let p = ccx.pinned(pinned_p)?;
            let _ = ccx.type_error("Export not found in imported module");
            let reason = ccx.caught()?;
            crate::reject_promise(&ccx, p, reason)
        });
        vm.unpin(pinned_p);
        return Ok(cx.undefined());
    }
    let val = match cx.get(ns, export_key) {
        Ok(v) => v,
        Err(Halt::Throw) => {
            let _ = cx.caught();
            let _ = vm.with_realm(caller_realm, || {
                let ccx = vm.scope();
                let p = ccx.pinned(pinned_p)?;
                let _ = ccx.type_error("Reading export threw in ShadowRealm.prototype.importValue");
                let reason = ccx.caught()?;
                crate::reject_promise(&ccx, p, reason)
            });
            vm.unpin(pinned_p);
            return Ok(cx.undefined());
        }
        Err(halt) => {
            vm.unpin(pinned_p);
            return Err(halt);
        }
    };
    let pinned_v = cx.pin(val);
    let res = vm.with_realm(caller_realm, || {
        let ccx = vm.scope();
        let p = ccx.pinned(pinned_p)?;
        let v = ccx.pinned(pinned_v)?;
        match wrap_value(&ccx, caller_realm, target_realm, v) {
            Ok(wrapped) => crate::resolve_promise(&ccx, p, wrapped),
            Err(Halt::Throw) => {
                let reason = ccx.caught()?;
                crate::reject_promise(&ccx, p, reason)
            }
            Err(halt) => Err(halt),
        }
    });
    vm.unpin(pinned_v);
    vm.unpin(pinned_p);
    res?;
    Ok(cx.undefined())
}

fn import_value_reject<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let callee = args.callee();
    let promise = cx.slot(callee, 0)?;
    let caller_realm = RealmId::from_raw(cx.to_number(cx.slot(callee, 1)?)? as u32);
    let vm = cx.vm();
    let pinned_p = cx.pin(promise);
    let res = vm.with_realm(caller_realm, || {
        let ccx = vm.scope();
        let p = ccx.pinned(pinned_p)?;
        let _ = ccx.type_error("Module import failed in ShadowRealm.prototype.importValue");
        let reason = ccx.caught()?;
        crate::reject_promise(&ccx, p, reason)
    });
    vm.unpin(pinned_p);
    res?;
    Ok(cx.undefined())
}

fn serde_escape_js(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}
