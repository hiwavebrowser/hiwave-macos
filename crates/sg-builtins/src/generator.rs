//! `%GeneratorFunction.prototype%` and `%GeneratorPrototype%`: what generator functions and the generators they
//! make inherit. The interpreter makes both kinds of object and runs them; `next`, `return` and `throw` are here.

use crate::iterator::result;
use crate::message::complain;
use crate::{kept, Out};
use sg_vm::{intrinsic, Args, Attrs, Class, Halt, Key, Scope, Sent, Store};

/// After `%IteratorPrototype%` is there.
pub(crate) fn install<S: Store>(outer: &Scope<'_, S>) -> Result<(), Halt> {
    let cx = outer.child();
    let functions = cx.object_with(cx.at(intrinsic::FUNCTION_PROTO), Class::Ordinary, 0)?;
    let generators = cx.object_with(cx.at(kept::ITERATOR_PROTO), Class::Ordinary, 0)?;
    cx.keep(kept::GENERATOR_FUNCTION_PROTO, functions);
    cx.keep(kept::GENERATOR_PROTO, generators);
    // `GeneratorFunction` is no global: a program reaches it through a generator function.
    let constructor = cx.constructor("GeneratorFunction", 1, from_text::<S>)?;
    cx.set_proto(constructor, cx.at(kept::FUNCTION))?;
    cx.define(constructor, cx.key("prototype")?, functions, Attrs::NONE)?;
    cx.define(functions, cx.key("constructor")?, constructor, Attrs::CONFIGURABLE)?;
    cx.define(functions, cx.key("prototype")?, generators, Attrs::CONFIGURABLE)?;
    cx.define(functions, Key::TO_STRING_TAG, cx.string("GeneratorFunction")?, Attrs::CONFIGURABLE)?;
    cx.define(generators, cx.key("constructor")?, functions, Attrs::CONFIGURABLE)?;
    cx.method(generators, "next", 1, next::<S>)?;
    cx.method(generators, "return", 1, return_::<S>)?;
    cx.method(generators, "throw", 1, throw::<S>)?;
    cx.define(generators, Key::TO_STRING_TAG, cx.string("Generator")?, Attrs::CONFIGURABLE)?;
    // `AsyncFunction` is likewise reached through an async function, not a global.
    let async_proto = cx.object_with(cx.at(intrinsic::FUNCTION_PROTO), Class::Ordinary, 0)?;
    cx.keep(kept::ASYNC_FUNCTION_PROTO, async_proto);
    let async_ctor = cx.constructor("AsyncFunction", 1, from_text::<S>)?;
    cx.set_proto(async_ctor, cx.at(kept::FUNCTION))?;
    cx.define(async_ctor, cx.key("prototype")?, async_proto, Attrs::NONE)?;
    cx.define(async_proto, cx.key("constructor")?, async_ctor, Attrs::CONFIGURABLE)?;
    cx.define(async_proto, Key::TO_STRING_TAG, cx.string("AsyncFunction")?, Attrs::CONFIGURABLE)
}

/// `GeneratorFunction(...)` makes a function from text, which no part of the engine does yet.
fn from_text<'s, S: Store>(_: &'s Scope<'_, S>, _: Args<'s>) -> Out<'s> {
    Err(Halt::Unsupported("a function from text"))
}

fn send<'s, S: Store>(cx: &'s Scope<'_, S>, args: &Args<'s>, method: &str, how: Sent) -> Out<'s> {
    let this = args.this();
    if !cx.is_object(this) || cx.class(this) != Class::Generator {
        return Err(complain(cx, &format!("Method [Generator].prototype.{method} called on incompatible receiver "), this, ""));
    }
    let value = if args.is_empty() { cx.undefined() } else { args.get(0) };
    let (value, done) = cx.send(this, how, value)?;
    result(cx, value, done)
}

fn next<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    send(cx, &args, "next", Sent::Next)
}

fn return_<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    send(cx, &args, "return", Sent::Return)
}

fn throw<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    send(cx, &args, "throw", Sent::Throw)
}
