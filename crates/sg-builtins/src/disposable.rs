//! `DisposableStack`: an object whose slot 0 is what it will dispose of, and `undefined` once it is disposed.
//!
//! That is an array no program sees, with [`EACH`] elements for each resource: a function, the value to call it with,
//! and whether that value is its argument (`adopt`) or its `this`. `AsyncDisposableStack` needs promises and is not
//! built yet.
use crate::error::suppress;
use crate::iterator::wrong_receiver;
use crate::message::{complain, register};
use crate::{built, constructor, create_from, kept, link, members, Out};
use sg_vm::{Args, Attrs, Class, ErrorKind, Halt, Key, Local, Scope, Store};

const RESOURCES: u8 = 0;

const EACH: u32 = 3;

pub(crate) fn install<S: Store>(outer: &Scope<'_, S>) -> Result<(), Halt> {
    let cx = outer.child();
    let proto = cx.object()?;
    cx.keep(kept::DISPOSABLE_STACK_PROTO, proto);
    let stack = constructor(&cx, "DisposableStack", 0, construct::<S>, proto, &[])?;
    link(&cx, proto, stack)?;
    let methods = [
        built("use", 1, use_value::<S>),
        built("dispose", 0, dispose::<S>),
        built("adopt", 2, adopt::<S>),
        built("defer", 1, defer::<S>),
        built("move", 0, move_out::<S>),
    ];
    members(&cx, proto, &methods)?;
    let disposed = cx.function("get disposed", 0, disposed::<S>)?;
    cx.define_accessor(proto, cx.key("disposed")?, disposed, cx.undefined(), Attrs::CONFIGURABLE)?;
    cx.define(proto, Key::DISPOSE, cx.get_named(proto, "dispose")?, Attrs::HIDDEN)?;
    cx.define(proto, Key::TO_STRING_TAG, cx.string("DisposableStack")?, Attrs::CONFIGURABLE)
}

fn construct<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    if args.new_target().is_none() {
        return Err(cx.type_error("Constructor DisposableStack requires 'new'"));
    }
    let stack = create_from(cx, &args, kept::DISPOSABLE_STACK_PROTO, Class::DisposableStack, 1)?;
    cx.set_slot(stack, RESOURCES, cx.array()?);
    Ok(stack)
}

/// `this`, which must be a stack, and its resources. `method` is the name an error gives it.
fn receiver<'s, S: Store>(cx: &'s Scope<'_, S>, args: &Args<'s>, method: &str) -> Result<(Local<'s>, Option<Local<'s>>), Halt> {
    let this = args.this();
    if !cx.is_object(this) || cx.class(this) != Class::DisposableStack {
        return Err(wrong_receiver(cx, this, method));
    }
    let resources = cx.slot(this, RESOURCES)?;
    Ok((this, (!cx.is_undefined(resources)).then_some(resources)))
}

/// As [`receiver`], for a method that a disposed stack refuses.
fn usable<'s, S: Store>(cx: &'s Scope<'_, S>, args: &Args<'s>, method: &str) -> Result<(Local<'s>, Local<'s>), Halt> {
    match receiver(cx, args, method)? {
        (this, Some(resources)) => Ok((this, resources)),
        (_, None) => Err(cx.error(ErrorKind::Reference, &format!("Cannot call {method} on an already-disposed DisposableStack"))),
    }
}

fn add<S: Store>(cx: &Scope<'_, S>, resources: Local, function: Local, value: Local, as_argument: bool) -> Result<(), Halt> {
    let end = cx.array_length(resources);
    for (i, part) in (end..).zip([function, value, cx.boolean(as_argument)]) {
        cx.define(resources, Key::Index(i), part, Attrs::DATA)?;
    }
    Ok(())
}

fn use_value<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (this, _) = usable(cx, &args, "DisposableStack.prototype.use")?;
    let value = args.get(0);
    if cx.is_nullish(value) {
        return Ok(value);
    }
    if !cx.is_object(value) {
        return Err(cx.type_error("An object is expected with `using` declarations"));
    }
    let method = cx.get(value, Key::DISPOSE)?;
    if !cx.is_callable(method) {
        return Err(cx.type_error("Symbol(Symbol.dispose) is not a function"));
    }
    // A getter may have disposed of the stack or moved what it had: then nobody will dispose of this value.
    let resources = cx.slot(this, RESOURCES)?;
    if !cx.is_undefined(resources) {
        add(cx, resources, method, value, false)?;
    }
    Ok(value)
}

fn adopt<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (_, resources) = usable(cx, &args, "DisposableStack.prototype.adopt")?;
    let (value, function) = (args.get(0), args.get(1));
    if !cx.is_callable(function) {
        return Err(complain(cx, "", function, " is not a function"));
    }
    add(cx, resources, function, value, true)?;
    Ok(value)
}

fn defer<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (_, resources) = usable(cx, &args, "DisposableStack.prototype.defer")?;
    let function = args.get(0);
    if !cx.is_callable(function) {
        return Err(complain(cx, "", function, " is not a function"));
    }
    add(cx, resources, function, cx.undefined(), false)?;
    Ok(cx.undefined())
}

/// `move`: a new stack has the resources, and this one is disposed.
fn move_out<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (this, resources) = usable(cx, &args, "DisposableStack.prototype.move")?;
    let new = cx.object_with(cx.at(kept::DISPOSABLE_STACK_PROTO), Class::DisposableStack, 1)?;
    cx.set_slot(new, RESOURCES, resources);
    cx.set_slot(this, RESOURCES, cx.undefined());
    Ok(new)
}

fn disposed<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (_, resources) = receiver(cx, &args, "get DisposableStack.prototype.disposed")?;
    Ok(cx.boolean(resources.is_none()))
}

/// `dispose`: the last resource goes first. An error does not keep the others from their turn, and the next one
/// hides it.
fn dispose<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (this, resources) = receiver(cx, &args, "DisposableStack.prototype.dispose")?;
    let Some(resources) = resources else { return Ok(cx.undefined()) };
    cx.set_slot(this, RESOURCES, cx.undefined());
    // `thrown` holds the error once `threw` says that there is one, and any object until then.
    let (thrown, mut threw) = (register(cx, resources)?, false);
    for first in (0..cx.array_length(resources)).step_by(EACH as usize).rev() {
        let each = cx.child();
        each.charge(1)?;
        let function = each.get(resources, Key::Index(first))?;
        let value = each.get(resources, Key::Index(first + 1))?;
        let as_argument = each.get(resources, Key::Index(first + 2))?;
        let done = if each.to_boolean(as_argument) {
            each.call(function, each.undefined(), &[value])
        } else {
            each.call(function, value, &[])
        };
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
