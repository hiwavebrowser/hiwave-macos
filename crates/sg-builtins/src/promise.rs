//! `Promise`: its constructor and methods. What a promise is, and the jobs it makes, are in [`state`]; the promises
//! rejected without a handler in [`rejected`].
mod many;
mod rejected;
mod state;

pub use rejected::{
    announce, announce_one, clear_rejections, end_of_turn, has_pending_rejections, late_handler_one, late_handlers,
    rejection_info, RejectionInfo,
};
pub use state::{new_promise, queue_call, reject as reject_promise, resolve as resolve_promise};

use crate::iterator::wrong_receiver;
use crate::map::species;
use crate::message::{complain, wrong_value};
use crate::reflect::not_applicable;
use crate::{built, constructor, create_from, kept, link, members, Out};
use sg_vm::{names, Args, Attrs, Class, Halt, Key, Local, NativeFn, Promises, Scope, Store};
use state::{caught, is_promise, reject, resolve, resolving_pair, then, unused, Reaction};

const PROTO: usize = kept::PROMISE;
const CONSTRUCTOR: usize = kept::PROMISE + 1;

pub(crate) fn install<S: Store>(outer: &Scope<'_, S>) -> Result<(), Halt> {
    let cx = outer.child();
    let proto = cx.object()?;
    cx.keep(PROTO, proto);
    let statics = [
        built("all", 1, many::all::<S>),
        built("allSettled", 1, many::all_settled::<S>),
        built("any", 1, many::any::<S>),
        built("race", 1, many::race::<S>),
        built("resolve", 1, resolve_static::<S>),
        built("reject", 1, reject_static::<S>),
        built("withResolvers", 0, with_resolvers::<S>),
        built("try", 1, try_static::<S>),
    ];
    let promise = constructor(&cx, "Promise", 1, construct::<S>, proto, &statics)?;
    cx.keep(CONSTRUCTOR, promise);
    species(&cx, promise)?;
    link(&cx, proto, promise)?;
    members(
        &cx,
        proto,
        &[built("then", 2, then_method::<S>), built("catch", 1, catch::<S>), built("finally", 1, finally::<S>)],
    )?;
    cx.define(proto, Key::TO_STRING_TAG, cx.string("Promise")?, Attrs::CONFIGURABLE)?;
    rejected::install(&cx)?;
    cx.vm().set_promises(Promises {
        run: state::run::<S>,
        make: new_promise::<S>,
        resolve: resolve::<S>,
        reject: reject::<S>,
        wait: wait::<S>,
    });
    Ok(())
}

/// `new Promise(executor)`.
fn construct<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    if args.new_target().is_none() {
        return Err(cx.type_error("Promise constructor cannot be invoked without 'new'"));
    }
    let executor = args.get(0);
    if !cx.is_callable(executor) {
        return Err(complain(cx, "Promise resolver ", executor, " is not a function"));
    }
    let promise = create_from(cx, &args, PROTO, Class::Promise, state::SLOTS)?;
    state::begin(cx, promise);
    let (resolve, reject) = resolving_pair(cx, promise)?;
    if let Some(error) = caught(cx, cx.call(executor, cx.undefined(), &[resolve, reject]))?.err() {
        let thrown = cx.take_throw_site().map(|s| s.origin).unwrap_or_default();
        if unused(cx, reject)? {
            cx.with_origin(thrown, || cx.call(reject, cx.undefined(), &[error]))?;
        }
    }
    Ok(promise)
}

/// A promise a method returns, and how it is settled (a `PromiseCapability`). Without functions it is one of the realm's
/// own `Promise`, which nobody else can settle: the constructor's code and `prototype` are known, so making it needs no
/// call, and no program can tell.
struct Capability<'s> {
    promise: Local<'s>,
    functions: Option<(Local<'s>, Local<'s>)>,
}

impl<'s> Capability<'s> {
    /// `NewPromiseCapability`.
    fn new<S: Store>(cx: &'s Scope<'_, S>, c: Local) -> Result<Self, Halt> {
        if cx.same(c, cx.at(CONSTRUCTOR)) {
            return Ok(Capability { promise: new_promise(cx)?, functions: None });
        }
        if !cx.is_constructor(c) {
            return Err(complain(cx, "", c, " is not a constructor"));
        }
        let executor = cx.closure("", 2, executor::<S>, false, 2)?;
        let promise = cx.construct(c, &[executor])?;
        let (resolve, reject) = (cx.slot(executor, 0)?, cx.slot(executor, 1)?);
        if !cx.is_callable(resolve) || !cx.is_callable(reject) {
            return Err(cx.type_error("Promise resolve or reject function is not callable"));
        }
        Ok(Capability { promise, functions: Some((resolve, reject)) })
    }

    /// The functions that settle it, for something that hands them on.
    fn functions<S: Store>(&self, cx: &'s Scope<'_, S>) -> Result<(Local<'s>, Local<'s>), Halt> {
        match self.functions {
            Some(functions) => Ok(functions),
            None => resolving_pair(cx, self.promise),
        }
    }

    fn settle<S: Store>(&self, cx: &Scope<'_, S>, end: Result<Local, Local>) -> Result<(), Halt> {
        let scope = cx.child();
        match (self.functions, end) {
            (None, Ok(value)) => resolve(&scope, self.promise, value),
            (None, Err(reason)) => reject(&scope, self.promise, reason),
            (Some((f, _)), Ok(value)) | (Some((_, f)), Err(value)) => {
                scope.call(f, scope.undefined(), &[value]).map(|_| ())
            }
        }
    }
}

/// What `NewPromiseCapability` gives a constructor as its executor: it keeps the two functions, once.
fn executor<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let this = args.callee();
    if !cx.is_undefined(cx.slot(this, 0)?) || !cx.is_undefined(cx.slot(this, 1)?) {
        return Err(cx.type_error("Promise executor has already been invoked with non-undefined arguments"));
    }
    cx.set_slot(this, 0, args.get(0));
    cx.set_slot(this, 1, args.get(1));
    Ok(cx.undefined())
}

/// `this` of a static method, which must be an object.
fn on_object<'s, S: Store>(cx: &Scope<'_, S>, args: &Args<'s>, method: &str) -> Out<'s> {
    if cx.is_object(args.this()) {
        Ok(args.this())
    } else {
        Err(cx.type_error(&format!("{method} called on non-object")))
    }
}

/// `PromiseResolve`: `value` itself when it is a promise `c` made.
fn promise_resolve<'s, S: Store>(cx: &'s Scope<'_, S>, c: Local, value: Local<'s>) -> Out<'s> {
    if is_promise(cx, value) && cx.same(cx.get(value, names::CONSTRUCTOR)?, c) {
        return Ok(value);
    }
    let made = Capability::new(cx, c)?;
    made.settle(cx, Ok(value))?;
    Ok(made.promise)
}

fn resolve_static<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    promise_resolve(cx, on_object(cx, &args, "PromiseResolve")?, args.get(0))
}

fn reject_static<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let made = Capability::new(cx, on_object(cx, &args, "PromiseReject")?)?;
    made.settle(cx, Err(args.get(0)))?;
    Ok(made.promise)
}

fn with_resolvers<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let made = Capability::new(cx, on_object(cx, &args, "Promise.withResolvers")?)?;
    let (resolve, reject) = made.functions(cx)?;
    let result = cx.object()?;
    for (name, value) in [("promise", made.promise), ("resolve", resolve), ("reject", reject)] {
        cx.define(result, cx.key(name)?, value, Attrs::DATA)?;
    }
    Ok(result)
}

fn try_static<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let made = Capability::new(cx, on_object(cx, &args, "Promise.try")?)?;
    let f = args.get(0);
    let rest: Vec<Local> = args.iter().skip(1).collect();
    let end = if cx.is_callable(f) {
        cx.call(f, cx.undefined(), &rest)
    } else if rest.is_empty() {
        Err(wrong_value(cx, f, " is not a function"))
    } else {
        Err(not_applicable(cx, f))
    };
    made.settle(cx, caught(cx, end)?)?;
    Ok(made.promise)
}

/// `SpeciesConstructor(promise, Promise)`.
fn species_constructor<'s, S: Store>(cx: &'s Scope<'_, S>, promise: Local) -> Out<'s> {
    let c = cx.get(promise, names::CONSTRUCTOR)?;
    if cx.is_undefined(c) {
        return Ok(cx.at(CONSTRUCTOR));
    }
    if !cx.is_object(c) {
        return Err(cx.type_error("The .constructor property is not an object"));
    }
    let species = cx.get(c, Key::SPECIES)?;
    if cx.is_nullish(species) {
        return Ok(cx.at(CONSTRUCTOR));
    }
    if !cx.is_constructor(species) {
        return Err(cx.type_error("object.constructor[Symbol.species] is not a constructor"));
    }
    Ok(species)
}

fn then_method<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let this = args.this();
    if !is_promise(cx, this) {
        return Err(wrong_receiver(cx, this, "Promise.prototype.then"));
    }
    let made = Capability::new(cx, species_constructor(cx, this)?)?;
    let handler = |i| if cx.is_callable(args.get(i)) { args.get(i) } else { cx.undefined() };
    then(
        cx,
        this,
        Reaction::Handlers { fulfilled: handler(0), rejected: handler(1), settles: made.promise, by: made.functions },
    )?;
    Ok(made.promise)
}

/// `Invoke(value, "then", handlers)`.
fn invoke_then<'s, S: Store>(cx: &'s Scope<'_, S>, value: Local, handlers: &[Local]) -> Out<'s> {
    if cx.is_nullish(value) {
        let what = if cx.is_undefined(value) { "undefined" } else { "null" };
        return Err(cx.type_error(&format!("Cannot read properties of {what} (reading 'then')")));
    }
    let then = cx.get(value, names::THEN)?;
    if !cx.is_callable(then) {
        return Err(wrong_value(cx, then, " is not a function"));
    }
    cx.call(then, value, handlers)
}

fn catch<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    invoke_then(cx, args.this(), &[cx.undefined(), args.get(0)])
}

// The slots of the functions `finally` gives to `then`.
const ON_FINALLY: u8 = 0;
const OF: u8 = 1;

fn finally<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let this = on_object(cx, &args, "Promise.prototype.finally")?;
    let (c, on_finally) = (species_constructor(cx, this)?, args.get(0));
    if !cx.is_callable(on_finally) {
        return invoke_then(cx, this, &[on_finally, on_finally]);
    }
    let after = |function: NativeFn<S>| -> Out<'s> {
        let f = cx.closure("", 1, function, false, 2)?;
        cx.set_slot(f, ON_FINALLY, on_finally);
        cx.set_slot(f, OF, c);
        Ok(f)
    };
    let (fulfilled, rejected) = (after(then_finally::<S>)?, after(catch_finally::<S>)?);
    invoke_then(cx, this, &[fulfilled, rejected])
}

/// Calls the program's function without the value and waits for what it returns; `end` then goes on with the value.
fn finally_then<'s, S: Store>(cx: &'s Scope<'_, S>, args: &Args<'s>, end: NativeFn<S>) -> Out<'s> {
    let withheld_code = match cx.current_origin().and_then(|o| o.withheld) {
        None => 0,
        Some(false) => 1,
        Some(true) => 2,
    };
    let result = cx.call(cx.slot(args.callee(), ON_FINALLY)?, cx.undefined(), &[])?;
    let promise = promise_resolve(cx, cx.slot(args.callee(), OF)?, result)?;
    let go_on = cx.closure("", 0, end, false, 2)?;
    cx.set_slot(go_on, 0, args.get(0));
    cx.set_slot(go_on, 1, cx.int(withheld_code));
    invoke_then(cx, promise, &[go_on])
}

fn then_finally<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    fn value<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
        cx.slot(args.callee(), 0)
    }
    finally_then(cx, &args, value::<S>)
}

fn catch_finally<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    fn thrower<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
        let code = cx.to_int32(cx.slot(args.callee(), 1)?)?;
        let withheld = match code {
            1 => Some(false),
            2 => Some(true),
            _ => None,
        };
        let halt = cx.throw(cx.slot(args.callee(), 0)?);
        if withheld.is_some() {
            cx.set_throw_site(Some(sg_vm::ThrowSite {
                origin: sg_vm::ScriptOrigin { name: std::rc::Rc::from(""), withheld },
                line: 0,
                column: 0,
            }));
        }
        Err(halt)
    }
    finally_then(cx, &args, thrower::<S>)
}

/// A pending promise of the realm's own `Promise`, for a function of the library that settles it with [`end`].
pub(crate) fn pending<'s, S: Store>(cx: &'s Scope<'_, S>) -> Out<'s> {
    new_promise(cx)
}

/// Settles what [`pending`] made.
pub(crate) fn end<S: Store>(cx: &Scope<'_, S>, promise: Local, end: Result<Local, Local>) -> Result<(), Halt> {
    match end {
        Ok(value) => resolve(cx, promise, value),
        Err(reason) => reject(cx, promise, reason),
    }
}

/// `Await` for a function of the library: one of the two functions is called once `value` is settled.
pub(crate) fn when<S: Store>(cx: &Scope<'_, S>, value: Local, fulfilled: Local, rejected: Local) -> Result<(), Halt> {
    let scope = cx.child();
    let promise = promise_resolve(&scope, scope.at(CONSTRUCTOR), value)?;
    // Nobody sees what the two return, but the job has a promise to settle with it.
    let settles = new_promise(&scope)?;
    then(&scope, promise, Reaction::Handlers { fulfilled, rejected, settles, by: None })
}

/// `Await`: a promise of the realm's own `Promise` is waited for as it is, whatever its `then` is; any other value
/// through a new one.
fn wait<S: Store>(cx: &Scope<'_, S>, value: Local, suspended: Local) -> Result<(), Halt> {
    let scope = cx.child();
    let promise = promise_resolve(&scope, scope.at(CONSTRUCTOR), value)?;
    then(&scope, promise, Reaction::Suspended(suspended))
}

/// `queueMicrotask`. It is the browser's and not the language's: a page's realm adds it, with length 1, and its errors
/// name the object it is on there.
pub fn queue_microtask<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let problem = match args.len() {
        0 => "1 argument required, but only 0 present.",
        _ if cx.is_callable(args.get(0)) => {
            queue_call(cx, args.get(0))?;
            return Ok(cx.undefined());
        }
        _ => "parameter 1 is not of type 'Function'.",
    };
    Err(cx.type_error(&format!("Failed to execute 'queueMicrotask' on 'Window': {problem}")))
}
