//! `Error`, the other error constructors and `Error.prototype`, and an error's `stack`.
use crate::iterator::Iteration;
use crate::message::{complain, joined_string, nearest, register};
use crate::{built, constructor, kept, link, members, Out};
use sg_vm::{intrinsic, names, Args, Attrs, Class, ErrorKind, Halt, Key, Kind, Local, NativeFn, Property, Scope, Store};

/// An error's own values: its `stack`, what is known of it, and the text of its message when it was made. An error
/// the interpreter threw has `undefined` in all three. An object that is no error and was given a `stack` has them in
/// an object of their own, under [`Key::CAPTURED_STACK`].
const STACK: u8 = 0;
const KNOWN: u8 = 1;
const MESSAGE: u8 = 2;

/// The first line is written on first read, followed by any captured suffix in [`STACK`].
const FIRST_LINE: i32 = 1;
/// In [`KNOWN`]: the stack is what [`STACK`] holds.
const SETTLED: i32 = 2;

pub(crate) fn install<S: Store>(outer: &Scope<'_, S>) -> Result<(), Halt> {
    let cx = outer.child();
    let constructors: [NativeFn<S>; 7] = [
        construct::<0, S>,
        construct::<1, S>,
        construct::<2, S>,
        construct::<3, S>,
        construct::<4, S>,
        construct::<5, S>,
        construct::<6, S>,
    ];
    for (i, kind) in ErrorKind::ALL.into_iter().enumerate() {
        let each = cx.child();
        let proto = each.at(intrinsic::ERROR_PROTO + i);
        let statics = if i == 0 { vec![built("captureStackTrace", 2, capture_stack_trace::<S>), built("isError", 1, is_error::<S>)] } else { Vec::new() };
        let f = constructor(&each, kind.name(), 1, constructors[i], proto, &statics)?;
        each.keep(kept::ERROR + i, f);
        // The realm gave the prototype its `name` and `message` before there was a constructor to come first.
        link(&each, proto, f)?;
        each.move_last(proto, names::NAME)?;
        each.move_last(proto, names::MESSAGE)?;
        if i == 0 {
            each.define(f, each.key("stackTraceLimit")?, each.int(10), Attrs::DATA)?;
            members(&each, proto, &[built("toString", 0, to_string::<S>)])?;
            each.keep(kept::ERROR_TO_STRING, each.get(proto, names::TO_STRING)?);
        } else {
            // The other constructors inherit from `Error` itself.
            each.set_proto(f, each.at(kept::ERROR))?;
        }
    }
    let proto = cx.object_with(cx.at(intrinsic::ERROR_PROTO), Class::Ordinary, 0)?;
    cx.keep(kept::AGGREGATE_ERROR_PROTO, proto);
    let f = constructor(&cx, "AggregateError", 2, aggregate::<S>, proto, &[])?;
    cx.set_proto(f, cx.at(kept::ERROR))?;
    link(&cx, proto, f)?;
    cx.define(proto, names::NAME, cx.string("AggregateError")?, Attrs::HIDDEN)?;
    cx.define(proto, names::MESSAGE, cx.key_value(names::EMPTY)?, Attrs::HIDDEN)?;
    let proto = cx.object_with(cx.at(intrinsic::ERROR_PROTO), Class::Ordinary, 0)?;
    cx.keep(kept::SUPPRESSED_ERROR_PROTO, proto);
    let f = constructor(&cx, "SuppressedError", 3, suppressed::<S>, proto, &[])?;
    cx.set_proto(f, cx.at(kept::ERROR))?;
    link(&cx, proto, f)?;
    cx.define(proto, names::NAME, cx.string("SuppressedError")?, Attrs::HIDDEN)?;
    cx.define(proto, names::MESSAGE, cx.key_value(names::EMPTY)?, Attrs::HIDDEN)?;
    cx.keep(intrinsic::STACK_GETTER, cx.function("", 0, stack::<S>)?);
    cx.keep(intrinsic::STACK_SETTER, cx.function("", 1, set_stack::<S>)?);
    Ok(())
}

/// `Error.isError`: whether the value was made by an error constructor, whatever its prototype is now.
fn is_error<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let value = args.get(0);
    Ok(cx.boolean(cx.is_object(value) && cx.class(value) == Class::Error))
}

/// The constructor of kind `KIND` in `ErrorKind::ALL`, called with or without `new`.
fn construct<'s, const KIND: usize, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    make(cx, &args, intrinsic::ERROR_PROTO + KIND, args.get(0), args.get(1))
}

/// What every error constructor does with its message and options.
fn make<'s, S: Store>(cx: &'s Scope<'_, S>, args: &Args<'s>, default: usize, message: Local<'s>, options: Local<'s>) -> Out<'s> {
    // The prototype is the `prototype` of what `new` was applied to when that is an object, and this kind's own
    // otherwise (`OrdinaryCreateFromConstructor`).
    let mut proto = cx.at(default);
    if let Some(target) = args.new_target() {
        let own = cx.get(target, names::PROTOTYPE)?;
        if cx.is_object(own) {
            proto = own;
        }
    }
    let error = cx.error_object(proto)?;
    let mut text = cx.key_value(names::EMPTY)?;
    if !cx.is_undefined(message) {
        text = cx.to_string(message)?;
        cx.define(error, names::MESSAGE, text, Attrs::HIDDEN)?;
    }
    if cx.is_object(options) && cx.has(options, names::CAUSE)? {
        let cause = cx.get(options, names::CAUSE)?;
        cx.define(error, names::CAUSE, cause, Attrs::HIDDEN)?;
    }
    cx.set_slot(error, MESSAGE, text);
    capture(cx, error, Some(args), None)?;
    Ok(error)
}

/// `AggregateError(errors, message, options)`: the errors come last, after the limit of the stack is read.
fn aggregate<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let error = make(cx, &args, kept::AGGREGATE_ERROR_PROTO, args.get(1), args.get(2))?;
    let list = cx.array()?;
    let errors = Iteration::open(cx, args.get(0))?;
    loop {
        let each = cx.child();
        let Some(one) = errors.step(&each)? else { break };
        each.define(list, Key::Index(each.array_length(list)), one, Attrs::DATA)?;
    }
    cx.define(error, cx.key("errors")?, list, Attrs::HIDDEN)?;
    Ok(error)
}

/// `SuppressedError(error, suppressed, message)`. It takes no options, so it has no `cause`.
fn suppressed<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let made = make(cx, &args, kept::SUPPRESSED_ERROR_PROTO, args.get(2), cx.undefined())?;
    hide(cx, made, args.get(0), args.get(1))?;
    Ok(made)
}

/// Gives a `SuppressedError` the error it was made for and the one that hides.
fn hide<S: Store>(cx: &Scope<'_, S>, made: Local, error: Local, hidden: Local) -> Result<(), Halt> {
    cx.define(made, cx.key("error")?, error, Attrs::HIDDEN)?;
    cx.define(made, cx.key("suppressed")?, hidden, Attrs::HIDDEN)
}

/// The `SuppressedError` for `error`, thrown while something was disposed of because of `hidden` or after it.
pub(crate) fn suppress<'s, S: Store>(cx: &'s Scope<'_, S>, error: Local, hidden: Local) -> Out<'s> {
    let made = cx.error_object(cx.at(kept::SUPPRESSED_ERROR_PROTO))?;
    let text = cx.string("An error was suppressed during disposal")?;
    cx.define(made, names::MESSAGE, text, Attrs::HIDDEN)?;
    cx.set_slot(made, MESSAGE, text);
    capture(cx, made, None, None)?;
    hide(cx, made, error, hidden)?;
    Ok(made)
}

/// The `AggregateError` a built-in throws, with the array of `errors`.
pub(crate) fn aggregate_of<'s, S: Store>(cx: &'s Scope<'_, S>, message: &str, errors: Local) -> Out<'s> {
    let error = cx.error_object(cx.at(kept::AGGREGATE_ERROR_PROTO))?;
    let text = cx.string(message)?;
    cx.define(error, names::MESSAGE, text, Attrs::HIDDEN)?;
    cx.define(error, cx.key("errors")?, errors, Attrs::HIDDEN)?;
    cx.set_slot(error, MESSAGE, text);
    capture(cx, error, None, None)?;
    Ok(error)
}

/// The property as text, or `missing` when it is `undefined`.
fn text_of<S: Store>(cx: &Scope<'_, S>, object: Local, key: Key, missing: &str) -> Result<Vec<u16>, Halt> {
    let scope = cx.child();
    let value = scope.get(object, key)?;
    if scope.is_undefined(value) {
        Ok(missing.encode_utf16().collect())
    } else {
        scope.to_units(value)
    }
}

fn to_string<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let error = args.this();
    if !cx.is_object(error) {
        return Err(complain(cx, "Method Error.prototype.toString called on incompatible receiver ", error, ""));
    }
    let name = text_of(cx, error, names::NAME, "Error")?;
    let message = text_of(cx, error, names::MESSAGE, "")?;
    cx.string_units(&joined_string(cx, name, message)?)
}

// ---- stack ----

/// Notes what can be said of the calls under way for the `stack` whose values are in `slots`. V8 looks for a plain
/// number in `Error.stackTraceLimit`, on `Error` or what it inherits from, without running a getter: with none the
/// stack is `undefined`, and with one that leaves no room for a call it is its first line.
fn capture<S: Store>(cx: &Scope<'_, S>, slots: Local, args: Option<&Args>, skip: Option<Local>) -> Result<(), Halt> {
    let scope = cx.child();
    let limit = match nearest(&scope, scope.at(kept::ERROR), scope.key("stackTraceLimit")?)? {
        Some((attrs, value, _)) if !attrs.accessor() && matches!(scope.kind(value), Kind::Int32 | Kind::Double) => Some(scope.to_number(value)?),
        _ => None,
    };
    let mut suffix = scope.undefined();
    let known = match limit {
        None => scope.int(SETTLED),
        Some(limit) if limit >= 1.0 => {
            let mut visited = 0;
            let frames = args.and_then(|args| frames(&scope, args, skip, limit as usize, &mut visited));
            scope.charge(visited)?;
            if let Some(text) = frames {
                scope.charge(crate::string::text::work(text.len()))?;
                if !text.is_empty() {
                    suffix = scope.string_units(&text)?;
                }
                scope.int(FIRST_LINE)
            } else {
                scope.undefined()
            }
        }
        Some(_) => scope.int(FIRST_LINE),
    };
    scope.set_slot(slots, STACK, suffix);
    scope.set_slot(slots, KNOWN, known);
    Ok(())
}

/// Write directly into the encoding the store expects. Bytes bound the number of units
/// from above. Only count exactly when that upper bound would reject the fragment.
struct StackText(Vec<u16>);

impl std::fmt::Write for StackText {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        let room = 32 * 1024 - self.0.len();
        if s.len() > room && (s.len() > 3 * room || s.encode_utf16().count() > room) {
            return Err(std::fmt::Error);
        }
        self.0.extend(s.encode_utf16());
        Ok(())
    }
}

#[test]
fn stack_limit_counts_utf16_units_and_never_splits_a_pair() {
    use std::fmt::Write;
    let mut text = StackText(vec![0; 32 * 1024 - 3]);
    text.write_str("界").unwrap();
    assert!(text.write_str("🌊a").is_err());
    text.write_str("🌊").unwrap();
    assert_eq!(text.0.len(), 32 * 1024);
    assert!(text.write_str("a").is_err());
}

/// Only the suffix survives the native call. No register, closure or script is kept alive by it.
/// Stop at the script or the requested limit. A native re-entry without enough callers, an
/// unpositioned instruction or a method needing receiver inference leaves the stack unknown.
fn frames<S: Store>(
    cx: &Scope<'_, S>, args: &Args, mut skip: Option<Local>, mut left: usize, visited: &mut u32,
) -> Option<Vec<u16>> {
    use std::fmt::Write;
    let mut text = StackText(Vec::new());
    let mut depth = 0;
    let mut caller = args;
    while left > 0 {
        *visited += 1;
        let Some((callee, f, pc, construct)) = caller.frame(depth) else {
            let (method, parent) = caller.callback_parent()?;
            caller = parent;
            depth = 0;
            if skip.is_none() {
                write!(text, "\n    at {method} (<anonymous>)").ok()?;
                left -= 1;
            }
            continue;
        };
        depth += 1;
        let script = cx.is_undefined(callee);
        if let Some(until) = skip {
            if script {
                return Some(text.0);
            }
            if cx.same(until, callee) {
                skip = None;
            }
            continue;
        }
        let at = f.position(pc as usize)?;
        if at.pc != pc || f.flags.method || (!script && f.source.is_none()) {
            return None;
        }
        let prefix = if construct { "new " } else { "" };
        let (name, open, close) = if script || f.name.is_empty() { ("", "", "") } else { (f.name.as_str(), " (", ")") };
        write!(text, "\n    at {prefix}{name}{open}<anonymous>:{}:{}{close}", at.line, at.column).ok()?;
        left -= 1;
        if script {
            break;
        }
    }
    Some(text.0)
}

/// `Error.captureStackTrace(object, constructorOpt)`: omit calls through the given function.
fn capture_stack_trace<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let object = args.get(0);
    if !cx.is_object(object) || cx.class(object) == Class::Proxy {
        return Err(cx.type_error("invalid_argument"));
    }
    if !cx.is_extensible(object)? {
        return Err(cx.type_error("Cannot define property stack, object is not extensible"));
    }
    let (getter, setter) = (cx.at(intrinsic::STACK_GETTER), cx.at(intrinsic::STACK_SETTER));
    let property = Property { getter: Some(getter), setter: Some(setter), enumerable: Some(false), configurable: Some(true), ..Property::default() };
    if !cx.define_own(object, names::STACK, &property)? {
        return Err(cx.type_error("Cannot redefine property: stack"));
    }
    let slots = if cx.class(object) == Class::Error {
        object
    } else {
        let slots = cx.object_with(cx.null(), Class::Ordinary, Class::ERROR_SLOTS)?;
        cx.define(object, Key::CAPTURED_STACK, slots, Attrs::WRITABLE)?;
        slots
    };
    capture(cx, slots, Some(&args), cx.is_callable(args.get(1)).then(|| args.get(1)))?;
    Ok(cx.undefined())
}

/// What a read or an assignment of `stack` through `value` is about: the nearest object that has one, `value` itself
/// or what it inherits from, and what holds its values.
fn owner_of<'s, S: Store>(cx: &'s Scope<'_, S>, value: Local) -> Result<Option<(Local<'s>, Local<'s>)>, Halt> {
    if !cx.is_object(value) {
        return Ok(None);
    }
    let (at, slots) = (register(cx, value)?, register(cx, value)?);
    loop {
        if cx.class(at) == Class::Proxy {
            return Ok(None);
        }
        if cx.class(at) == Class::Error {
            cx.assign(slots, at);
            return Ok(Some((at, slots)));
        }
        let each = cx.child();
        each.charge(1)?;
        if let Some((_, captured, _)) = each.own(at, Key::CAPTURED_STACK)? {
            cx.assign(slots, captured);
            return Ok(Some((at, slots)));
        }
        let proto = each.proto(at)?;
        if !each.is_object(proto) {
            return Ok(None);
        }
        cx.assign(at, proto);
    }
}

fn is_known<S: Store>(cx: &Scope<'_, S>, slots: Local, known: i32) -> Result<bool, Halt> {
    let scope = cx.child();
    Ok(scope.same(scope.slot(slots, KNOWN)?, scope.int(known)))
}

/// Render the first line lazily. A missing capture still stops the program.
fn stack<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let Some((owner, slots)) = owner_of(cx, args.this())? else { return Ok(cx.undefined()) };
    if is_known(cx, slots, SETTLED)? {
        return cx.slot(slots, STACK);
    }
    if !is_known(cx, slots, FIRST_LINE)? {
        return Err(Halt::Unsupported("an error's stack"));
    }
    let prepare = cx.get_named(cx.at(kept::ERROR), "prepareStackTrace")?;
    if cx.is_callable(prepare) {
        return Err(Halt::Unsupported("Error.prepareStackTrace"));
    }
    let mut text = match first_line(cx, owner, slots) {
        Ok(units) => units,
        // V8 writes what went wrong in the line's place.
        Err(Halt::Throw) => {
            let thrown = cx.caught()?;
            let mut units: Vec<u16> = "<error".encode_utf16().collect();
            if cx.is_object(thrown) {
                if cx.class(thrown) != Class::Error {
                    return Err(Halt::Unsupported("the stack of an error whose name throws an object"));
                }
                let text = || joined_string(cx, text_of(cx, thrown, names::NAME, "Error")?, text_of(cx, thrown, names::MESSAGE, "")?);
                let text = text().map_err(|halt| match halt {
                    Halt::Throw => Halt::Unsupported("the stack of an error whose name throws, twice"),
                    other => other,
                })?;
                units.extend(": ".encode_utf16());
                units.extend(text);
            }
            units.push(u16::from(b'>'));
            units
        }
        Err(halt) => return Err(halt),
    };
    // Writing the line ran the program's code, which may have given the object another stack meanwhile.
    if !is_known(cx, slots, FIRST_LINE)? {
        return Err(Halt::Unsupported("a stack that changes while it is read"));
    }
    let suffix = cx.slot(slots, STACK)?;
    if cx.is_string(suffix) {
        cx.charge(crate::string::text::work(crate::string::text::length(cx, suffix)))?;
        cx.store().with_string(cx.peek(suffix), |units| text.extend_from_slice(units));
    }
    let text = cx.string_units(&text)?;
    cx.set_slot(slots, STACK, text);
    cx.set_slot(slots, KNOWN, cx.int(SETTLED));
    Ok(text)
}

/// The first line of a stack: the name as it is now, and an error's message as it was when the error was made.
fn first_line<S: Store>(cx: &Scope<'_, S>, owner: Local, slots: Local) -> Result<Vec<u16>, Halt> {
    let name = text_of(cx, owner, names::NAME, "Error")?;
    let scope = cx.child();
    let kept = scope.slot(slots, MESSAGE)?;
    let message = if scope.is_string(kept) {
        scope.units(kept)
    } else if scope.class(owner) == Class::Error {
        return Err(Halt::Unsupported("the message an error was made with"));
    } else {
        text_of(&scope, owner, names::MESSAGE, "")?
    };
    joined_string(cx, name, message)
}

/// The setter that goes with [`stack`]: the object keeps the value, whatever has become of its property.
fn set_stack<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    if let Some((_, slots)) = owner_of(cx, args.this())? {
        cx.set_slot(slots, STACK, args.get(0));
        cx.set_slot(slots, KNOWN, cx.int(SETTLED));
    }
    Ok(cx.undefined())
}
