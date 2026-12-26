//! `DisposableStack` and `AsyncDisposableStack`: objects whose slot 0 is what they will dispose of, and `undefined` once
//! they are disposed.
//!
//! That is an array no program sees, with [`EACH`] elements for each resource: a function, the value to call it with,
//! and how (one of the three below). How the asynchronous one goes through them is in [`later`].
mod later;

use crate::error::suppress;
use crate::iterator::wrong_receiver;
use crate::message::{complain, register};
use crate::{built, constructor, create_from, kept, link, members, Out};
use sg_vm::{Args, Attrs, Class, ErrorKind, Halt, Key, Local, NativeFn, Scope, Store};

const RESOURCES: u8 = 0;

const EACH: u32 = 3;

/// The value is the function's `this`.
const AS_THIS: i32 = 0;
/// The value is its argument (`adopt`).
const AS_ARGUMENT: i32 = 1;
/// As the first, for a `Symbol.dispose` of an asynchronous stack: what it returns is not waited for.
const AT_ONCE: i32 = 2;

/// Which of the two a function here belongs to.
struct Which {
    name: &'static str,
    class: Class,
    proto: usize,
}

const fn which(later: bool) -> Which {
    if later {
        Which { name: "AsyncDisposableStack", class: Class::AsyncDisposableStack, proto: kept::ASYNC_DISPOSABLE_STACK_PROTO }
    } else {
        Which { name: "DisposableStack", class: Class::DisposableStack, proto: kept::DISPOSABLE_STACK_PROTO }
    }
}

pub(crate) fn install<S: Store>(cx: &Scope<'_, S>) -> Result<(), Halt> {
    install_one::<false, S>(cx, "dispose", dispose::<S>, Key::DISPOSE)?;
    install_one::<true, S>(cx, "disposeAsync", later::dispose::<S>, Key::ASYNC_DISPOSE)
}

fn install_one<const LATER: bool, S: Store>(outer: &Scope<'_, S>, end: &str, dispose: NativeFn<S>, key: Key) -> Result<(), Halt> {
    let cx = outer.child();
    let Which { name, proto: kept, .. } = which(LATER);
    let proto = cx.object()?;
    cx.keep(kept, proto);
    let stack = constructor(&cx, name, 0, construct::<LATER, S>, proto, &[])?;
    link(&cx, proto, stack)?;
    let methods = [
        built("use", 1, use_value::<LATER, S>),
        built(end, 0, dispose),
        built("adopt", 2, adopt::<LATER, S>),
        built("defer", 1, defer::<LATER, S>),
        built("move", 0, move_out::<LATER, S>),
    ];
    members(&cx, proto, &methods)?;
    let disposed = cx.function("get disposed", 0, disposed::<LATER, S>)?;
    cx.define_accessor(proto, cx.key("disposed")?, disposed, cx.undefined(), Attrs::CONFIGURABLE)?;
    cx.define(proto, key, cx.get_named(proto, end)?, Attrs::HIDDEN)?;
    cx.define(proto, Key::TO_STRING_TAG, cx.string(name)?, Attrs::CONFIGURABLE)
}

fn construct<'s, const LATER: bool, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    if args.new_target().is_none() {
        return Err(cx.type_error(&format!("Constructor {} requires 'new'", which(LATER).name)));
    }
    let stack = create_from(cx, &args, which(LATER).proto, which(LATER).class, 1)?;
    cx.set_slot(stack, RESOURCES, cx.array()?);
    Ok(stack)
}

/// `this`, which must be a stack, and its resources. `method` is what an error calls the function.
fn receiver<'s, S: Store>(cx: &'s Scope<'_, S>, args: &Args<'s>, class: Class, method: &str) -> Result<(Local<'s>, Option<Local<'s>>), Halt> {
    let this = args.this();
    if !cx.is_object(this) || cx.class(this) != class {
        return Err(wrong_receiver(cx, this, method));
    }
    let resources = cx.slot(this, RESOURCES)?;
    Ok((this, (!cx.is_undefined(resources)).then_some(resources)))
}

/// As [`receiver`], for a method that a disposed stack refuses.
fn usable<'s, const LATER: bool, S: Store>(cx: &'s Scope<'_, S>, args: &Args<'s>, method: &str) -> Result<(Local<'s>, Local<'s>), Halt> {
    let Which { name, class, .. } = which(LATER);
    let method = format!("{name}.prototype.{method}");
    match receiver(cx, args, class, &method)? {
        (this, Some(resources)) => Ok((this, resources)),
        // Chrome says `DisposableStack` for both.
        (_, None) => Err(cx.error(ErrorKind::Reference, &format!("Cannot call {method} on an already-disposed DisposableStack"))),
    }
}

fn add<S: Store>(cx: &Scope<'_, S>, resources: Local, function: Local, value: Local, how: i32) -> Result<(), Halt> {
    let end = cx.array_length(resources);
    for (i, part) in (end..).zip([function, value, cx.int(how)]) {
        cx.define(resources, Key::Index(i), part, Attrs::DATA)?;
    }
    Ok(())
}

/// The function that disposes of an object, and how it is called.
fn disposer<'s, const LATER: bool, S: Store>(cx: &'s Scope<'_, S>, value: Local) -> Result<(Local<'s>, i32), Halt> {
    if LATER {
        let method = cx.get(value, Key::ASYNC_DISPOSE)?;
        if cx.is_callable(method) {
            return Ok((method, AS_THIS));
        }
        if !cx.is_nullish(method) {
            return Err(cx.type_error("Symbol(Symbol.asyncDispose) is not a function"));
        }
    }
    let method = cx.get(value, Key::DISPOSE)?;
    if cx.is_callable(method) {
        Ok((method, if LATER { AT_ONCE } else { AS_THIS }))
    } else {
        Err(cx.type_error("Symbol(Symbol.dispose) is not a function"))
    }
}

fn use_value<'s, const LATER: bool, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (this, resources) = usable::<LATER, S>(cx, &args, "use")?;
    let value = args.get(0);
    if cx.is_nullish(value) {
        if LATER {
            // Nothing to call, but the end of the stack waits a turn for it.
            add(cx, resources, cx.undefined(), value, AS_THIS)?;
        }
        return Ok(value);
    }
    if !cx.is_object(value) {
        return Err(cx.type_error("An object is expected with `using` declarations"));
    }
    let (method, how) = disposer::<LATER, S>(cx, value)?;
    // A getter may have disposed of the stack or moved what it had: then nobody will dispose of this value.
    let resources = cx.slot(this, RESOURCES)?;
    if !cx.is_undefined(resources) {
        add(cx, resources, method, value, how)?;
    }
    Ok(value)
}

fn adopt<'s, const LATER: bool, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (_, resources) = usable::<LATER, S>(cx, &args, "adopt")?;
    let (value, function) = (args.get(0), args.get(1));
    if !cx.is_callable(function) {
        return Err(complain(cx, "", function, " is not a function"));
    }
    add(cx, resources, function, value, AS_ARGUMENT)?;
    Ok(value)
}

fn defer<'s, const LATER: bool, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (_, resources) = usable::<LATER, S>(cx, &args, "defer")?;
    let function = args.get(0);
    if !cx.is_callable(function) {
        return Err(complain(cx, "", function, " is not a function"));
    }
    add(cx, resources, function, cx.undefined(), AS_THIS)?;
    Ok(cx.undefined())
}

/// `move`: a new stack has the resources, and this one is disposed.
fn move_out<'s, const LATER: bool, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (this, resources) = usable::<LATER, S>(cx, &args, "move")?;
    let new = cx.object_with(cx.at(which(LATER).proto), which(LATER).class, 1)?;
    cx.set_slot(new, RESOURCES, resources);
    cx.set_slot(this, RESOURCES, cx.undefined());
    Ok(new)
}

fn disposed<'s, const LATER: bool, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let Which { name, class, .. } = which(LATER);
    let (_, resources) = receiver(cx, &args, class, &format!("get {name}.prototype.disposed"))?;
    Ok(cx.boolean(resources.is_none()))
}

/// Calls the function of the resource whose elements begin at `first`: how it is called, and what came of it.
fn call<'s, S: Store>(cx: &'s Scope<'_, S>, resources: Local, first: u32) -> Result<(i32, Out<'s>), Halt> {
    let function = cx.get(resources, Key::Index(first))?;
    let value = cx.get(resources, Key::Index(first + 1))?;
    let how = cx.to_int32(cx.get(resources, Key::Index(first + 2))?)?;
    let end = if how == AS_ARGUMENT { cx.call(function, cx.undefined(), &[value]) } else { cx.call(function, value, &[]) };
    Ok((how, end))
}

/// `dispose`: the last resource goes first. An error does not keep the others from their turn, and the next one
/// hides it.
fn dispose<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (this, resources) = receiver(cx, &args, Class::DisposableStack, "DisposableStack.prototype.dispose")?;
    let Some(resources) = resources else { return Ok(cx.undefined()) };
    cx.set_slot(this, RESOURCES, cx.undefined());
    // `thrown` holds the error once `threw` says that there is one, and any object until then.
    let (thrown, mut threw) = (register(cx, resources)?, false);
    for first in (0..cx.array_length(resources)).step_by(EACH as usize).rev() {
        let each = cx.child();
        each.charge(1)?;
        let done = call(&each, resources, first)?.1;
        match done {
            Ok(_) => {}
            Err(Halt::Throw) => {
                let mut error = each.caught()?;
                if threw {
                    error = suppress(&each, error, thrown)?;
                }
                cx.assign(thrown, error);
                threw = true;
            }
            Err(halt) => return Err(halt),
        }
    }
    if threw {
        Err(cx.throw(thrown))
    } else {
        Ok(cx.undefined())
    }
}
