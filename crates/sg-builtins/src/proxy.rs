//! `Proxy` and `Proxy.revocable`.
use crate::{built, global, members, Out};
use sg_vm::{Args, Attrs, Halt, Scope, Store};

pub(crate) fn install<S: Store>(outer: &Scope<'_, S>) -> Result<(), Halt> {
    let cx = outer.child();
    // `Proxy` has no `prototype` property of its own.
    let proxy = cx.constructor("Proxy", 2, construct::<S>)?;
    members(&cx, proxy, &[built("revocable", 2, revocable::<S>)])?;
    global(&cx, "Proxy", proxy)
}

/// `new Proxy(target, handler)`.
fn construct<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    if args.new_target().is_none() {
        return Err(cx.type_error("Constructor Proxy requires 'new'"));
    }
    cx.new_proxy(args.get(0), args.get(1))
}

/// `Proxy.revocable(target, handler)`: returns `{ proxy, revoke }` where `revoke` is an anonymous non-constructor.
fn revocable<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let proxy = cx.new_proxy(args.get(0), args.get(1))?;
    let revoke = cx.closure("", 0, revoke_fn::<S>, false, 1)?;
    cx.set_slot(revoke, 0, proxy);
    let out = cx.object()?;
    cx.define(out, cx.key("proxy")?, proxy, Attrs::DATA)?;
    cx.define(out, cx.key("revoke")?, revoke, Attrs::DATA)?;
    Ok(out)
}

/// The `revoke` closure returned by `Proxy.revocable`: idempotent, clears its reference to the proxy on first call.
fn revoke_fn<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let callee = args.callee();
    let proxy = cx.slot(callee, 0)?;
    if cx.is_object(proxy) {
        cx.revoke_proxy(proxy);
        cx.set_slot(callee, 0, cx.null());
    }
    Ok(cx.undefined())
}
